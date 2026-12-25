//! Runs the built `w3d` with a temporary home and an empty path. The manifests
//! here pin every version, so nothing goes to the network.
use std::path::Path;
use std::process::{Command, Output};

const MANIFEST: &str = r#"
schema = 1
[icm]
name = "Muster Bau"
version = "1.2.0"
[tool.twentycrm]
title = "Twenty CRM"
bin = "twentycrm"
version = "0.1.0"
source = { type = "github-release", repo = "wir-drei-digital/twenty-crm-cli" }
auth = { type = "key", key = "api-key" }
[tool.icm-pim]
bin = "icm-pim"
source = { type = "icm" }
auth = { type = "none" }
"#;

pub fn w3d(home: &Path, args: &[&str]) -> Output {
    let empty = home.join("empty-path");
    std::fs::create_dir_all(&empty).unwrap();
    Command::new(env!("CARGO_BIN_EXE_w3d"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("PATH", &empty)
        .output()
        .unwrap()
}

fn home() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn status_without_an_icm_says_how_to_choose_one() {
    let home = home();
    let out = w3d(home.path(), &["status"]);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("w3d icm use"), "{err}");
}

#[test]
fn a_wrong_call_exits_two() {
    let home = home();
    assert_eq!(w3d(home.path(), &["frobnicate"]).status.code(), Some(2));
    assert_eq!(
        w3d(home.path(), &["status", "--nope"]).status.code(),
        Some(2)
    );
    assert_eq!(w3d(home.path(), &[]).status.code(), Some(2));
}

#[test]
fn icm_use_then_status_json_is_one_line() {
    let home = home();
    let icm = home.path().join("muster-bau");
    std::fs::create_dir_all(icm.join("_system")).unwrap();
    std::fs::write(icm.join("_system/icm.toml"), MANIFEST).unwrap();

    let out = w3d(home.path(), &["icm", "use", icm.to_str().unwrap()]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let out = w3d(home.path(), &["status", "--json"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.trim_end().lines().count(), 1);
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["icm"]["name"], "Muster Bau");
    assert_eq!(json["tools"][0]["id"], "twentycrm");
    assert_eq!(json["tools"][0]["install"]["state"], "missing");
    assert_eq!(json["tools"][0]["target"], "0.1.0");
    assert_eq!(json["tools"][1]["install"]["state"], "managed_by_icm");

    let out = w3d(home.path(), &["status"]);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("Twenty CRM") && text.contains("nicht installiert"),
        "{text}"
    );
}

#[test]
fn icm_use_on_a_folder_without_manifest_fails() {
    let home = home();
    let out = w3d(home.path(), &["icm", "use", home.path().to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("icm.toml"));
}

fn chosen(home: &Path) {
    let icm = home.join("muster-bau");
    std::fs::create_dir_all(&icm).unwrap();
    std::fs::write(icm.join("icm.toml"), MANIFEST).unwrap();
    assert_eq!(
        w3d(home, &["icm", "use", icm.to_str().unwrap()])
            .status
            .code(),
        Some(0)
    );
}

#[test]
fn install_needs_a_tool_or_all_but_not_both() {
    let home = home();
    chosen(home.path());
    assert_eq!(w3d(home.path(), &["install"]).status.code(), Some(2));
    assert_eq!(
        w3d(home.path(), &["install", "twentycrm", "--all"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(w3d(home.path(), &["update"]).status.code(), Some(2));
}

#[test]
fn install_refuses_a_tool_of_the_icm_and_an_unknown_one() {
    let home = home();
    chosen(home.path());
    let out = w3d(home.path(), &["install", "icm-pim"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("ICM selbst"));
    let out = w3d(home.path(), &["install", "nope"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("nope"));
}

fn w3d_with_stdin(home: &Path, args: &[&str], input: &str) -> Output {
    use std::io::Write;
    use std::process::Stdio;
    let empty = home.join("empty-path");
    std::fs::create_dir_all(&empty).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_w3d"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("PATH", &empty)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn login_of_a_key_tool_without_input_exits_two_and_says_how() {
    let home = home();
    chosen(home.path());
    let out = w3d(home.path(), &["login", "twentycrm"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Standardeingabe"));
}

#[test]
fn login_of_a_tool_that_is_not_installed_fails_without_showing_the_key() {
    let home = home();
    chosen(home.path());
    let out = w3d_with_stdin(home.path(), &["login", "twentycrm"], "tw-SECRET-99\n");
    assert_eq!(out.status.code(), Some(1));
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(all.contains("nicht installiert"), "{all}");
    assert!(!all.contains("tw-SECRET-99"));
}

#[test]
fn cloud_connect_refuses_plain_http_and_status_says_not_connected() {
    let home = home();
    let out = w3d(home.path(), &["cloud", "connect", "http://x.wirdrei.cloud"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("https"));
    let out = w3d(home.path(), &["cloud", "status", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        r#"{"state":"not_connected"}"#
    );
}

#[test]
fn cloud_connect_takes_the_browser_or_with_code_the_device_code() {
    let home = home();
    // Both ways check the address before anything opens or goes out.
    let out = w3d(
        home.path(),
        &["cloud", "connect", "--code", "http://x.wirdrei.cloud"],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("https"));
    let help = w3d(home.path(), &["cloud", "connect", "--help"]);
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(
        text.contains("--code") && text.contains("Browser"),
        "{text}"
    );
}

#[test]
fn install_all_exits_one_when_a_tool_fails() {
    let home = home();
    let icm = home.path().join("broken");
    std::fs::create_dir_all(&icm).unwrap();
    // No tool here needs the network: one is unreadable, one comes with the ICM.
    std::fs::write(
        icm.join("icm.toml"),
        "schema = 1\n[icm]\nname = \"B\"\n[tool.bad]\nsource = { type = \"github-release\", repo = \"a/b\" }\n[tool.pim]\nbin = \"icm-pim\"\nsource = { type = \"icm\" }\n",
    )
    .unwrap();
    assert_eq!(
        w3d(home.path(), &["icm", "use", icm.to_str().unwrap()])
            .status
            .code(),
        Some(0)
    );
    let out = w3d(home.path(), &["install", "--all"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("bad"));
}

#[test]
fn login_with_a_line_break_inside_the_key_exits_two() {
    let home = home();
    chosen(home.path());
    let out = w3d_with_stdin(home.path(), &["login", "twentycrm"], "tw-ONE\ntw-TWO\n");
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("Zeilenumbruch"), "{err}");
    assert!(!err.contains("tw-ONE"));
}

#[test]
fn control_characters_from_the_manifest_never_reach_the_terminal() {
    let home = home();
    let icm = home.path().join("evil");
    std::fs::create_dir_all(&icm).unwrap();
    std::fs::write(
        icm.join("icm.toml"),
        "schema = 1\n[icm]\nname = \"Evil\\u001b]0;title\\u0007\"\n[tool.pim]\ntitle = \"Pim\\u001b[2J\"\ndescription = \"line\\rover\"\nbin = \"icm-pim\"\nsource = { type = \"icm\" }\n",
    )
    .unwrap();
    assert_eq!(
        w3d(home.path(), &["icm", "use", icm.to_str().unwrap()])
            .status
            .code(),
        Some(0)
    );
    let out = w3d(home.path(), &["status"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Pim"), "{text}");
    assert!(
        !text.chars().any(|c| c.is_control() && c != '\n'),
        "{text:?}"
    );
}

#[test]
fn cloud_fetch_needs_an_icm_and_a_folder() {
    let home = home();
    assert_eq!(w3d(home.path(), &["cloud", "fetch"]).status.code(), Some(2));
    assert_eq!(
        w3d(home.path(), &["cloud", "fetch", "Muster Bau"])
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn cloud_fetch_without_a_cloud_fails_and_creates_nothing() {
    let home = home();
    let folder = home.path().join("muster-bau");
    let out = w3d(
        home.path(),
        &["cloud", "fetch", "Muster Bau", folder.to_str().unwrap()],
    );
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("nicht mit einer Cloud"), "{err}");
    assert!(!folder.exists());
}

#[test]
fn cloud_icms_json_is_one_line_with_hints() {
    let home = home();
    let out = w3d(home.path(), &["cloud", "icms", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(text.lines().count(), 1);
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["icms"], serde_json::json!([]));
    assert_eq!(json["hints"][0]["code"], "cloud_icms");
}

/// `w3d` with an `SSL_CERT_FILE` that is not there.
fn with_a_useless_cert_file(home: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_w3d"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("SSL_CERT_FILE", home.join("not-there.pem"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    (out.status.code(), text)
}

#[test]
fn a_useless_cert_file_stops_only_what_needs_the_network() {
    let home = home();
    let icm = home.path().join("icm");
    std::fs::create_dir_all(&icm).unwrap();
    std::fs::write(icm.join("icm.toml"), MANIFEST).unwrap();
    for args in [
        &["version"][..],
        &["icm", "use", icm.to_str().unwrap()],
        &["status"],
        &["cloud", "status"],
        &["whoami", "--offline"],
    ] {
        assert_eq!(
            with_a_useless_cert_file(home.path(), args),
            (Some(0), String::new()),
            "{args:?}"
        );
    }
    let connect = ["cloud", "connect", "--code", "https://cloud.example.com"];
    let (code, error) = with_a_useless_cert_file(home.path(), &connect);
    assert_eq!(code, Some(1));
    assert!(error.contains("SSL_CERT_FILE"), "{error}");
}
