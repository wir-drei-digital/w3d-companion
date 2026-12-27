//! `w3d version` names the version from the workspace `Cargo.toml` in its
//! first line, exactly as `w3d --version` does (the app reads that one). It
//! touches nothing, so it runs with an empty environment and in a sandbox.
use std::path::Path;
use std::process::{Command, Output};

fn w3d(home: &Path, extra: &[(&str, &Path)], args: &[&str]) -> Output {
    let empty = home.join("empty-path");
    std::fs::create_dir_all(&empty).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_w3d"));
    command
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("USERPROFILE", home)
        .env("APPDATA", home.join(".config"))
        .envs(std::env::var_os("SystemRoot").map(|root| ("SystemRoot", root)))
        .env("PATH", &empty);
    for (name, value) in extra {
        command.env(name, value);
    }
    command.output().unwrap()
}

/// The version in `[workspace.package]` of the root `Cargo.toml`.
fn workspace_version() -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let text = std::fs::read_to_string(root).unwrap();
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[workspace.package]";
            continue;
        }
        if let Some(rest) = line.strip_prefix("version") {
            if in_package {
                let value = rest.trim().trim_start_matches('=').trim();
                return value.trim_matches('"').to_string();
            }
        }
    }
    panic!("no version in [workspace.package]");
}

#[test]
fn version_prints_the_workspace_version_like_the_flag() {
    let home = tempfile::tempdir().unwrap();
    let version = workspace_version();
    assert_eq!(version, env!("CARGO_PKG_VERSION"));

    let sub = w3d(home.path(), &[], &["version"]);
    let flag = w3d(home.path(), &[], &["--version"]);
    assert_eq!(sub.status.code(), Some(0));
    assert_eq!(flag.status.code(), Some(0));
    let sub_out = String::from_utf8(sub.stdout).unwrap();
    let flag_out = String::from_utf8(flag.stdout).unwrap();
    assert_eq!(sub_out, flag_out);
    assert_eq!(
        sub_out.lines().next(),
        Some(format!("w3d {version}").as_str())
    );
    assert!(
        sub.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&sub.stderr)
    );
}

#[test]
fn version_holds_in_a_sandbox_and_writes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let hub = home.path().join("hub-missing");
    let out = w3d(home.path(), &[("HUB_DIR", &hub)], &["version"]);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text, format!("w3d {}\n", workspace_version()));
    let left: Vec<_> = std::fs::read_dir(home.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name != "empty-path")
        .collect();
    assert!(left.is_empty(), "{left:?}");
}
