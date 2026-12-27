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
        .env("USERPROFILE", home)
        .env("APPDATA", home.join(".config"))
        .envs(std::env::var_os("SystemRoot").map(|root| ("SystemRoot", root)))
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
    assert!(err.contains("w3d workspace use"), "{err}");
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

    let out = w3d(home.path(), &["workspace", "use", icm.to_str().unwrap()]);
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
fn the_old_name_icm_use_does_the_same() {
    let home = home();
    let mut answers = Vec::new();
    for name in ["workspace", "icm"] {
        let folder = home.path().join(name).join("muster-bau");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("icm.toml"), MANIFEST).unwrap();
        let path = w3d_core::real_path(&folder).unwrap();
        let path = path.to_str().unwrap();
        let (code, stdout, stderr) = said(home.path(), &[name, "use", folder.to_str().unwrap()]);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{name}");
        assert!(stdout.contains(path), "{name}: {stdout}");
        answers.push(stdout.replace(path, "…"));
        // The folder is chosen now, also over the one before.
        let (_, status, _) = said(home.path(), &["status", "--json"]);
        let json: serde_json::Value = serde_json::from_str(&status).unwrap();
        assert_eq!(json["icm"]["path"], path, "{name}");
    }
    assert_eq!(answers[0], answers[1]);
}

/// The one sentence for an ICM without `icm.toml`.
const NO_MANIFEST: &str = "Dieser Workspace nennt keine Werkzeuge: Im Ordner liegt keine icm.toml.";

/// Exit code, standard output and standard error.
fn said(home: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let out = w3d(home, args);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

/// Chooses a folder without a manifest; its path as `w3d` names it.
fn chosen_without_manifest(home: &Path) -> String {
    let icm = home.join("muster-bau");
    std::fs::create_dir_all(&icm).unwrap();
    let path = w3d_core::real_path(&icm).unwrap().display().to_string();
    let (code, stdout, stderr) = said(home, &["workspace", "use", icm.to_str().unwrap()]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_eq!(
        stdout,
        format!("Workspace gewählt: muster-bau ({path})\n{NO_MANIFEST}\n")
    );
    path
}

#[test]
fn an_icm_without_manifest_is_chosen_and_its_status_reads_well() {
    let home = home();
    let path = chosen_without_manifest(home.path());
    assert_eq!(
        said(home.path(), &["status"]),
        (
            Some(0),
            format!("muster-bau  {path}\nCloud: nicht verbunden\n  Hinweis: {NO_MANIFEST}\n"),
            String::new()
        )
    );
    let (code, stdout, stderr) = said(home.path(), &["status", "--json"]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_eq!(stdout.lines().count(), 1);
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["icm"].get("manifest"), Some(&serde_json::Value::Null));
    assert_eq!(json["tools"], serde_json::json!([]));
    assert_eq!(json["hints"][0]["code"], "no_manifest");

    let (code, stdout, _) = said(home.path(), &["whoami"]);
    assert_eq!(code, Some(0));
    assert!(stdout.contains("Workspace: muster-bau ("), "{stdout}");
    assert!(!stdout.contains("Werkzeuge"), "{stdout}");
}

#[test]
fn without_a_manifest_there_is_nothing_to_install_and_no_tool_to_name() {
    let home = home();
    chosen_without_manifest(home.path());
    for args in [
        &["install"][..],
        &["install", "--all"],
        &["install", "--all", "--pinned"],
        &["update"],
        &["update", "--all"],
    ] {
        assert_eq!(
            said(home.path(), args),
            (Some(0), format!("{NO_MANIFEST}\n"), String::new()),
            "{args:?}"
        );
    }
    for args in [
        &["install", "bexio"][..],
        &["update", "bexio"],
        &["login", "bexio"],
        &["logout", "bexio"],
    ] {
        assert_eq!(
            said(home.path(), args),
            (Some(1), String::new(), format!("{NO_MANIFEST}\n")),
            "{args:?}"
        );
    }
    assert!(!home.path().join(".icm").exists(), "nothing was fetched");
}

#[test]
fn a_file_or_a_folder_that_is_gone_is_no_icm_without_tools() {
    let home = home();
    let file = home.path().join("brief.md");
    std::fs::write(&file, "x").unwrap();
    let (code, _, stderr) = said(home.path(), &["workspace", "use", file.to_str().unwrap()]);
    assert_eq!(code, Some(1));
    assert!(stderr.contains("kein Ordner"), "{stderr}");

    let path = chosen_without_manifest(home.path());
    std::fs::remove_dir(&path).unwrap();
    for args in [
        &["status"][..],
        &["install"],
        &["update"],
        &["install", "--all"],
        &["login", "bexio"],
    ] {
        let (code, stdout, stderr) = said(home.path(), args);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{args:?}");
        assert!(stderr.contains(&path), "{stderr}");
        assert!(stderr.contains("w3d workspace use"), "{stderr}");
        assert!(!stderr.contains(NO_MANIFEST), "{stderr}");
    }
}

#[test]
fn install_without_a_tool_gives_the_error_of_the_icm() {
    let home = home();
    // No ICM is chosen, then one whose manifest breaks later.
    for (sentence, chosen) in [("w3d workspace use", false), ("kein gültiges TOML", true)] {
        if chosen {
            let path = chosen_without_manifest(home.path());
            std::fs::write(Path::new(&path).join("icm.toml"), "schema = ").unwrap();
        }
        for args in [&["install"][..], &["update"], &["install", "--all"]] {
            let (code, stdout, stderr) = said(home.path(), args);
            assert_eq!((code, stdout.as_str()), (Some(1), ""), "{args:?}");
            assert!(stderr.contains(sentence), "{args:?}: {stderr}");
        }
    }
}

#[cfg(unix)]
#[test]
fn control_characters_in_the_path_of_the_icm_never_reach_the_terminal() {
    let home = home();
    let icm = home.path().join("Muster\u{1b}[2J Bau\r");
    std::fs::create_dir_all(&icm).unwrap();
    for args in [
        &["workspace", "use", icm.to_str().unwrap()][..],
        &["status"],
    ] {
        let (code, stdout, stderr) = said(home.path(), args);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{args:?}");
        assert!(stdout.contains("/Muster Bau"), "{stdout:?}");
        assert!(
            !stdout.chars().any(|c| c.is_control() && c != '\n'),
            "{stdout:?}"
        );
    }
}

fn chosen(home: &Path) {
    let icm = home.join("muster-bau");
    std::fs::create_dir_all(&icm).unwrap();
    std::fs::write(icm.join("icm.toml"), MANIFEST).unwrap();
    assert_eq!(
        w3d(home, &["workspace", "use", icm.to_str().unwrap()])
            .status
            .code(),
        Some(0)
    );
}

#[test]
fn install_needs_a_tool_or_all_but_not_both() {
    let home = home();
    chosen(home.path());
    let (code, stdout, stderr) = said(home.path(), &["install"]);
    assert_eq!((code, stdout.as_str()), (Some(2), ""));
    assert!(stderr.contains("w3d install --all"), "{stderr}");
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
    assert!(String::from_utf8_lossy(&out.stderr).contains("Workspace selbst"));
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
        .env("USERPROFILE", home)
        .env("APPDATA", home.join(".config"))
        .envs(std::env::var_os("SystemRoot").map(|root| ("SystemRoot", root)))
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
        w3d(home.path(), &["workspace", "use", icm.to_str().unwrap()])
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
        w3d(home.path(), &["workspace", "use", icm.to_str().unwrap()])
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
    // `icms` is the old name of the command.
    for name in ["workspaces", "icms"] {
        let out = w3d(home.path(), &["cloud", name, "--json"]);
        assert_eq!(out.status.code(), Some(0), "{name}");
        let text = String::from_utf8_lossy(&out.stdout);
        assert_eq!(text.lines().count(), 1);
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["icms"], serde_json::json!([]));
        assert_eq!(json["hints"][0]["code"], "cloud_icms");
    }
}

/// `w3d` with an `SSL_CERT_FILE` that is not there.
fn with_a_useless_cert_file(home: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_w3d"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("USERPROFILE", home)
        .env("APPDATA", home.join(".config"))
        .envs(std::env::var_os("SystemRoot").map(|root| ("SystemRoot", root)))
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
        &["workspace", "use", icm.to_str().unwrap()],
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
