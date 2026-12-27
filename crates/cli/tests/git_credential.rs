//! `w3d cloud git-credential` as git calls it, with a temporary home. Only
//! calls that end before the store of the sign-in: this program has the real one, so what
//! the helper answers when connected is tested in the core with fakes
//! (`crates/core/tests/cloud_git.rs`).
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};

const CLOUD: &str = "https://cloud.example.com";
const OWN: &str = "protocol=https\nhost=git.cloud.example.com\n\n";

fn start(home: &Path, args: &[&str], sandbox: bool) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_w3d"));
    command
        .args(["cloud", "git-credential"])
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("USERPROFILE", home)
        .env("APPDATA", home.join(".config"))
        .envs(std::env::var_os("SystemRoot").map(|root| ("SystemRoot", root)))
        .env("PATH", home.join("empty-path"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if sandbox {
        command.env("HUB_DIR", home.join("hub"));
    }
    command.spawn().unwrap()
}

fn finish(mut child: Child, input: &str) -> Output {
    // One that does not read is gone already.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

fn call(args: &[&str], input: &str) -> (Option<i32>, String, String) {
    let home = tempfile::tempdir().unwrap();
    let out = finish(start(home.path(), args, false), input);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

#[test]
fn without_a_connection_git_is_told_to_stop_and_the_person_what_to_do() {
    let (code, stdout, stderr) = call(&["--cloud", CLOUD, "get"], OWN);
    assert_eq!(code, Some(0));
    assert_eq!(stdout, "quit=1\n");
    assert!(
        stderr.contains("w3d cloud connect https://cloud.example.com"),
        "{stderr}"
    );
}

#[test]
fn for_anything_else_it_is_silent_and_succeeds() {
    let foreign = "protocol=https\nhost=git.example.com\n\n";
    for (args, input) in [
        (vec!["--cloud", CLOUD, "get"], foreign),
        (vec!["get"], OWN),
        (vec!["--cloud", CLOUD, "store"], OWN),
        (vec!["--cloud", CLOUD, "erase"], OWN),
        (vec!["--cloud", CLOUD, "capability"], ""),
        (vec!["--cloud", CLOUD], OWN),
    ] {
        assert_eq!(
            call(&args, input),
            (Some(0), String::new(), String::new()),
            "{args:?}"
        );
    }
}

#[test]
fn in_a_sandbox_it_is_refused_like_every_cloud_command() {
    let home = tempfile::tempdir().unwrap();
    let out = finish(start(home.path(), &["--cloud", CLOUD, "get"], true), OWN);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(!out.stderr.is_empty());
}

#[test]
fn the_help_does_not_list_it() {
    let out = Command::new(env!("CARGO_BIN_EXE_w3d"))
        .args(["cloud", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(out.stdout).unwrap();
    assert!(help.contains("disconnect"), "{help}");
    assert!(!help.contains("git-credential"), "{help}");
}

/// Ctrl-C at `git pull` reaches the helper too, and so does a SIGTERM to the
/// whole group. It goes on, or a renewal the Hub already counted would never
/// reach the store. SIGQUIT and SIGKILL still end it.
#[cfg(unix)]
#[test]
fn what_stops_git_does_not_stop_it_halfway() {
    let home = tempfile::tempdir().unwrap();
    let child = start(home.path(), &["--cloud", CLOUD, "get"], false);
    // It waits for its input now.
    std::thread::sleep(std::time::Duration::from_secs(1));
    for signal in ["-INT", "-HUP", "-TERM"] {
        let sent = Command::new("/bin/kill")
            .args([signal, &child.id().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
    }
    let out = finish(child, OWN);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, b"quit=1\n");
}
