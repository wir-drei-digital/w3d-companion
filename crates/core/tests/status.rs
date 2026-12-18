mod common;

use common::*;
use semver::Version;
use w3d_core::ports::Output;
use w3d_core::status::{parse_auth, parse_version};
use w3d_core::{AuthState, InstallState, ToolStatus};

const ONE: &str = r#"
schema = 1
[icm]
name = "Test"
[tool.twentycrm]
bin = "twentycrm"
version = "0.2.0"
source = { type = "github-release", repo = "wir-drei-digital/twenty-crm-cli" }
auth = { type = "key", key = "api-key" }
"#;

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

fn only(world: &World) -> ToolStatus {
    world.app().status().unwrap().tools.remove(0)
}

#[test]
fn not_there_is_missing() {
    let world = World::new();
    world.icm(ONE);
    let s = only(&world);
    assert_eq!(s.install, InstallState::Missing);
    assert_eq!(s.target, Some(v("0.2.0")));
    assert!(matches!(s.auth, AuthState::Unknown { .. }));
}

#[test]
fn in_our_folder_with_the_target_is_installed() {
    let world = World::new();
    world.icm(ONE);
    let path = world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.2.0");
    assert_eq!(
        only(&world).install,
        InstallState::Installed {
            version: v("0.2.0"),
            path
        }
    );
}

#[test]
fn older_is_update_available() {
    let world = World::new();
    world.icm(ONE);
    let path = world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.1.0");
    assert_eq!(
        only(&world).install,
        InstallState::UpdateAvailable {
            version: v("0.1.0"),
            path
        }
    );
}

#[test]
fn newer_than_the_manifest_is_newer_than_pinned() {
    let world = World::new();
    world.icm(ONE);
    let path = world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.3.0");
    assert_eq!(
        only(&world).install,
        InstallState::NewerThanPinned {
            version: v("0.3.0"),
            path
        }
    );
}

#[test]
fn only_in_the_path_is_missing() {
    let world = World::new();
    world.icm(ONE);
    let other = world.dir.path().join("usr-local-bin");
    world.fakecli(&other, "twentycrm", "twentycrm 0.2.0");
    world.env.path.lock().unwrap().push(other);
    assert_eq!(only(&world).install, InstallState::Missing);
    assert!(world.runner.commands().is_empty());
}

#[test]
fn only_in_the_old_folder_is_elsewhere() {
    let world = World::new();
    world.icm(ONE);
    let old = world.env.home.join("Library/Application Support/icm");
    let path = world.fakecli(&old, "twentycrm", "twentycrm 0.1.0");
    assert_eq!(
        only(&world).install,
        InstallState::Elsewhere {
            version: v("0.1.0"),
            path
        }
    );
}

#[test]
fn our_folder_wins_over_the_old_folder() {
    let world = World::new();
    world.icm(ONE);
    world.fakecli(&world.legacy_dir(), "twentycrm", "twentycrm 0.1.0");
    let ours = world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.2.0");
    assert_eq!(
        only(&world).install,
        InstallState::Installed {
            version: v("0.2.0"),
            path: ours
        }
    );
}

#[test]
fn source_icm_is_managed_by_icm() {
    let world = World::new();
    world.icm(SPEC_EXAMPLE);
    let status = world.app().status().unwrap();
    let pim = status.tools.iter().find(|t| t.id == "icm-pim").unwrap();
    assert_eq!(pim.install, InstallState::ManagedByIcm);
    assert_eq!(pim.auth, AuthState::NotNeeded);
}

#[test]
fn a_broken_tool_does_not_block_the_others() {
    let world = World::new();
    world.icm(&SPEC_EXAMPLE.replace("bin = \"bexio\"\n", ""));
    let status = world.app().status().unwrap();
    assert!(
        matches!(status.tools[0].install, InstallState::Unreadable { ref reason } if reason.contains("bin"))
    );
    assert_eq!(status.tools[1].install, InstallState::Missing);
    assert_eq!(status.tools[2].install, InstallState::ManagedByIcm);
}

#[test]
fn a_program_without_version_is_unreadable_with_reason() {
    let world = World::new();
    world.icm(ONE);
    world.fakecli(&world.env.bin_dir(), "twentycrm", "no number here");
    assert!(
        matches!(only(&world).install, InstallState::Unreadable { ref reason } if reason.contains("Versionsnummer"))
    );
}

#[test]
fn windows_appends_exe() {
    let mut world = World::new();
    world.env.os = w3d_core::ports::Os::Windows;
    world.icm(ONE);
    world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.2.0");
    assert_eq!(only(&world).install, InstallState::Missing);
    let path = world.fakecli(&world.env.bin_dir(), "twentycrm.exe", "twentycrm 0.2.0");
    assert_eq!(
        only(&world).install,
        InstallState::Installed {
            version: v("0.2.0"),
            path
        }
    );
}

#[test]
fn the_first_version_number_of_the_first_line_counts() {
    assert_eq!(parse_version("m365 0.1.0\n"), Some(v("0.1.0")));
    assert_eq!(
        parse_version("twentycrm 0.1.0 (commit abc, tested against Twenty 1.2)\nmore 9.9.9"),
        Some(v("0.1.0"))
    );
    assert_eq!(parse_version("bexio version v1.4.2"), Some(v("1.4.2")));
    assert_eq!(parse_version("nothing"), None);
}

fn ok(stdout: &str) -> Output {
    Output {
        code: Some(0),
        stdout: stdout.into(),
        stderr: String::new(),
    }
}

#[test]
fn auth_status_json_maps_to_states() {
    assert_eq!(
        parse_auth(&ok("{\"signed_in\":true}\n")),
        AuthState::SignedIn
    );
    assert_eq!(
        parse_auth(&ok("{\"signed_in\":false}")),
        AuthState::SignedOut
    );
    assert_eq!(
        parse_auth(&ok("{\"mode\":\"pat\",\"missing\":[]}")),
        AuthState::SignedIn
    );
    assert_eq!(parse_auth(&ok("{\"mode\":\"pat\"}")), AuthState::SignedIn);
    assert_eq!(parse_auth(&ok("{\"mode\":\"none\"}")), AuthState::SignedOut);
    assert_eq!(
        parse_auth(&ok("{\"mode\":\"oauth\",\"missing\":[\"client_id\"]}")),
        AuthState::SignedOut
    );
    assert!(matches!(
        parse_auth(&ok("signed in as bob")),
        AuthState::Unknown { .. }
    ));
    let failed = Output {
        code: Some(3),
        stdout: "{\"signed_in\":true}".into(),
        stderr: "config broken".into(),
    };
    assert!(
        matches!(parse_auth(&failed), AuthState::Unknown { reason } if reason.contains("config broken"))
    );
}

#[test]
fn auth_is_read_from_the_cli() {
    let world = World::new();
    world.icm(ONE);
    let path = world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.2.0");
    std::fs::write(
        sidecar(&path, "auth"),
        "{\"mode\":\"pat\",\"missing\":[]}\n",
    )
    .unwrap();
    assert_eq!(only(&world).auth, AuthState::SignedIn);
    std::fs::write(sidecar(&path, "auth-exit"), "1").unwrap();
    assert!(matches!(only(&world).auth, AuthState::Unknown { .. }));
}

#[test]
fn auth_none_is_not_needed_without_starting_the_cli() {
    let world = World::new();
    world.icm(&ONE.replace(
        "auth = { type = \"key\", key = \"api-key\" }",
        "auth = { type = \"none\" }",
    ));
    let path = world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.2.0");
    assert_eq!(only(&world).auth, AuthState::NotNeeded);
    let calls = std::fs::read_to_string(sidecar(&path, "args")).unwrap();
    assert!(!calls.contains("auth"), "{calls}");
}

const LATEST: &str = r#"
schema = 1
[icm]
name = "Test"
[tool.m365]
bin = "m365"
source = { type = "github-release", repo = "wir-drei-digital/m365-cli" }
auth = { type = "browser" }
"#;

const LATEST_URL: &str = "https://github.com/wir-drei-digital/m365-cli/releases/latest";

#[test]
fn without_version_the_target_is_the_newest_release_held_six_hours() {
    let world = World::new();
    world.icm(LATEST);
    world.http.get(
        LATEST_URL,
        redirect("https://github.com/wir-drei-digital/m365-cli/releases/tag/v0.4.1"),
    );
    let s = only(&world);
    assert_eq!(s.target, Some(v("0.4.1")));
    assert!(s.hints.iter().any(|h| h.code == "latest_release"));
    assert_eq!(world.http.count(LATEST_URL), 1);

    // Within six hours, no second request.
    world.env.advance(5 * 3600);
    assert_eq!(only(&world).target, Some(v("0.4.1")));
    assert_eq!(world.http.count(LATEST_URL), 1);

    // After six hours, asked again.
    world.http.get(
        LATEST_URL,
        redirect("https://github.com/wir-drei-digital/m365-cli/releases/tag/v0.5.0"),
    );
    world.env.advance(2 * 3600);
    assert_eq!(only(&world).target, Some(v("0.5.0")));
    assert_eq!(world.http.count(LATEST_URL), 2);
}

#[test]
fn without_network_the_last_answer_counts() {
    let world = World::new();
    world.icm(LATEST);
    world.http.get(
        LATEST_URL,
        redirect("https://github.com/wir-drei-digital/m365-cli/releases/tag/v0.4.1"),
    );
    only(&world);
    world.http.get(LATEST_URL, Reply::Offline);
    world.env.advance(7 * 3600);
    let s = only(&world);
    assert_eq!(s.target, Some(v("0.4.1")));
    assert!(s.hints.iter().any(|h| h.code == "latest_stale"));
}

#[test]
fn without_any_answer_the_target_is_empty_with_a_hint() {
    let world = World::new();
    world.icm(LATEST);
    let s = only(&world);
    assert_eq!(s.target, None);
    assert!(s.hints.iter().any(|h| h.code == "no_target"));
}

#[test]
fn a_tool_from_the_newest_release_is_never_newer_than_pinned() {
    let world = World::new();
    world.icm(LATEST);
    world.http.get(
        LATEST_URL,
        redirect("https://github.com/wir-drei-digital/m365-cli/releases/tag/v0.4.1"),
    );
    world.fakecli(&world.env.bin_dir(), "m365", "m365 0.5.0");
    assert!(matches!(
        only(&world).install,
        InstallState::Installed { .. }
    ));
}

#[test]
fn status_json_has_snake_case_fields_and_state_tags() {
    let world = World::new();
    world.icm(SPEC_EXAMPLE);
    world.fakecli(&world.env.bin_dir(), "bexio", "bexio 0.1.0");
    let json = serde_json::to_value(world.app().status().unwrap()).unwrap();
    let bexio = &json["tools"][0];
    assert_eq!(bexio["install"]["state"], "installed");
    assert_eq!(bexio["install"]["version"], "0.1.0");
    assert_eq!(bexio["auth"]["state"], "signed_out");
    assert_eq!(bexio["target"], "0.1.0");
    assert_eq!(json["tools"][2]["install"]["state"], "managed_by_icm");
    assert_eq!(json["tools"][2]["auth"]["state"], "not_needed");
    assert_eq!(json["icm"]["name"], "Muster Bau");
}

#[test]
fn a_hanging_cli_is_stopped_and_does_not_block_the_others() {
    let world = World::new();
    world.icm(SPEC_EXAMPLE);
    let bexio = world.fakecli(&world.env.bin_dir(), "bexio", "bexio 0.1.0");
    std::fs::write(sidecar(&bexio, "sleep-version"), "5").unwrap();
    let twenty = world.fakecli(&world.env.bin_dir(), "twentycrm", "twentycrm 0.1.0");
    std::fs::write(sidecar(&twenty, "sleep-status"), "5").unwrap();
    let app = world
        .app()
        .with_probe_timeout(std::time::Duration::from_millis(300));
    let started = std::time::Instant::now();
    let status = app.status().unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert!(
        matches!(&status.tools[0].install, InstallState::Unreadable { reason } if reason.contains("nicht geantwortet")),
        "{:?}",
        status.tools[0].install
    );
    assert!(matches!(
        status.tools[1].install,
        InstallState::Installed { .. }
    ));
    assert!(
        matches!(&status.tools[1].auth, AuthState::Unknown { reason } if reason.contains("nicht geantwortet")),
        "{:?}",
        status.tools[1].auth
    );
}

#[test]
fn each_tool_says_what_its_sign_in_needs() {
    let world = World::new();
    world.icm(
        r#"
schema = 1
[icm]
name = "Test"
[tool.m365]
bin = "m365"
source = { type = "github-release", repo = "wir-drei-digital/m365-cli" }
version = "0.1.0"
auth = { type = "browser" }
[tool.twentycrm]
bin = "twentycrm"
version = "0.1.0"
source = { type = "github-release", repo = "wir-drei-digital/twenty-crm-cli" }
auth = { type = "key", field = "API-Schlüssel", key = "api-key" }
[tool.pim]
bin = "icm-pim"
source = { type = "icm" }
auth = { type = "none" }
[tool.broken]
title = "Kaputt"
source = { type = "icm" }
"#,
    );
    let status = world.app().status().unwrap();
    let json = serde_json::to_value(&status).unwrap();
    let login: Vec<_> = json["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["login"].clone())
        .collect();
    assert_eq!(
        login,
        vec![
            serde_json::json!({"kind": "browser"}),
            serde_json::json!({"kind": "key", "field": "API-Schlüssel"}),
            serde_json::json!({"kind": "nothing"}),
            serde_json::json!({"kind": "nothing"}),
        ]
    );
}

#[test]
fn a_broken_config_is_kept_aside_and_reported() {
    let world = World::new();
    let dir = world.env.home.join("config").join("w3d");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), "{ not json").unwrap();
    let app = world.app();
    assert!(app.status().is_err());
    assert_eq!(
        std::fs::read_to_string(dir.join("config.json.broken")).unwrap(),
        "{ not json"
    );
    let folder = world.dir.path().join("icm");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("icm.toml"), ONE).unwrap();
    app.use_icm(&folder).unwrap();
    let status = app.status().unwrap();
    let hint = status
        .hints
        .iter()
        .find(|h| h.code == "config_broken")
        .expect("reported");
    assert!(
        hint.message.contains("config.json.broken"),
        "{}",
        hint.message
    );
    assert!(app
        .status()
        .unwrap()
        .hints
        .iter()
        .all(|h| h.code != "config_broken"));
}
