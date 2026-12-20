//! `release/build --check` builds nothing: it checks the archive names against
//! the rule of `docs/manifest.md` and that the three version fields agree.
//! The mismatch case runs on a copy in a temporary folder, never on the repo.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn have_bash() -> bool {
    Command::new("bash")
        .arg("--version")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

fn check(root: &Path) -> Output {
    Command::new("bash")
        .arg("release/build")
        .arg("--check")
        .current_dir(root)
        .output()
        .unwrap()
}

#[test]
fn check_passes_on_the_repo() {
    if !have_bash() {
        eprintln!("bash fehlt, Test übersprungen");
        return;
    }
    let out = check(&repo());
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.starts_with(&format!("OK: Version {}", env!("CARGO_PKG_VERSION"))),
        "{text}"
    );
}

/// A copy of the script and the three files with a version, in a temporary folder.
fn copy() -> tempfile::TempDir {
    let real = repo();
    let copy = tempfile::tempdir().unwrap();
    for file in [
        "release/build",
        "Cargo.toml",
        "app/package.json",
        "app/src-tauri/tauri.conf.json",
    ] {
        let to = copy.path().join(file);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(real.join(file), &to).unwrap();
    }
    copy
}

#[test]
fn check_refuses_a_version_outside_the_naming_rule() {
    if !have_bash() {
        eprintln!("bash fehlt, Test übersprungen");
        return;
    }
    let copy = copy();
    let cargo = copy.path().join("Cargo.toml");
    let text = std::fs::read_to_string(&cargo).unwrap();
    let own = format!("version = \"{}\"", env!("CARGO_PKG_VERSION"));
    assert!(text.contains(&own), "{text}");
    std::fs::write(&cargo, text.replacen(&own, "version = \"1.0\"", 1)).unwrap();

    let out = check(copy.path());
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("w3d_1.0_"), "{err}");
    assert!(err.contains("passt nicht zur Regel"), "{err}");
    assert!(out.stdout.is_empty());
}

#[test]
fn check_names_a_version_that_differs() {
    if !have_bash() {
        eprintln!("bash fehlt, Test übersprungen");
        return;
    }
    let copy = copy();
    let root = copy.path();
    let package = root.join("app/package.json");
    let text = std::fs::read_to_string(&package).unwrap();
    let own = format!("\"version\": \"{}\"", env!("CARGO_PKG_VERSION"));
    assert!(text.contains(&own), "{text}");
    std::fs::write(&package, text.replacen(&own, "\"version\": \"9.9.9\"", 1)).unwrap();

    let out = check(root);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("app/package.json"), "{err}");
    assert!(err.contains("9.9.9"), "{err}");
    assert!(err.contains("Die Versionen weichen ab"), "{err}");
    assert!(out.stdout.is_empty());
}
