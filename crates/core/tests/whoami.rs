//! `whoami`: a local part that needs no network, and a cloud part from the Hub
//! in a sandbox or from the connection of a device.
mod common;

use common::{reply, World, SPEC_EXAMPLE};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use w3d_core::cloud::{ACCOUNT, SERVICE};
use w3d_core::config::{CloudRef, Config};
use w3d_core::hub::Environment;
use w3d_core::ports::Env;
use w3d_core::whoami::{self, CloudState};

const KEY: &str = "pod-key-made-up-for-the-test";
const URL: &str = "http://hub.test.invalid";
const CLOUD: &str = "https://hub.example.com";

fn whoami_url() -> String {
    format!("{URL}/pod/v1/tools/whoami")
}

/// A world in a sandbox: `HUB_DIR` names a folder with an access file.
fn sandbox() -> World {
    let world = World::new();
    let dir = world.dir.path().join("hub");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("access.json"),
        json!({"url": URL, "key": KEY}).to_string(),
    )
    .unwrap();
    world.env.set_var("HUB_DIR", dir.to_str().unwrap());
    world
}

fn hub_answer() -> String {
    json!({"data": {
        "environment": "sandbox",
        "kind": "run",
        "sandbox": {"id": "sbx_1", "name": "Akten"},
        "person": null,
        "agent": {"name": "Akten"},
        "harness": "opencode",
        "cloud": {"origin": CLOUD}
    }})
    .to_string()
}

fn as_json(who: &whoami::Whoami) -> Value {
    let line = serde_json::to_string(who).unwrap();
    assert!(!line.contains('\n'));
    serde_json::from_str(&line).unwrap()
}

fn asked(world: &World) -> u64 {
    world.secrets.asked.load(Ordering::SeqCst)
}

/// A device connected to `CLOUD`: the address in the config, a refresh token
/// in the (fake) keychain.
fn device_connected(world: &World) {
    Config {
        cloud: Some(CloudRef {
            origin: CLOUD.into(),
        }),
        ..Config::default()
    }
    .save(&world.env)
    .unwrap();
    world.secrets.store.lock().unwrap().insert(
        (SERVICE.into(), ACCOUNT.into()),
        json!({"origin": CLOUD, "refresh_token": "refresh-made-up"}).to_string(),
    );
}

fn icm_folder(root: &Path, manifest_at: &str) -> PathBuf {
    let folder = root.join("muster");
    let file = folder.join(manifest_at);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        file,
        "schema = 1\n[icm]\nname = \"muster\"\nversion = \"1.2.0\"\n",
    )
    .unwrap();
    folder
}

// The sandbox.

#[test]
fn in_a_sandbox_the_hub_names_kind_sandbox_agent_and_harness() {
    let world = sandbox();
    world.http.post(&whoami_url(), reply(200, hub_answer()));
    let who = world.app().whoami(false);
    assert_eq!(
        as_json(&who),
        json!({
            "environment": "sandbox",
            "kind": "run",
            "cloud": {"origin": CLOUD, "state": "connected"},
            "person": null,
            "agent": {"name": "Akten"},
            "sandbox": {"id": "sbx_1", "name": "Akten"},
            "device": null,
            "icm": null,
            "harness": "opencode"
        })
    );
    let sent = world.http.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].body.as_deref(), Some("{}"));
    let text = whoami::text(&who);
    assert_eq!(
        text,
        format!("Umgebung: Sandbox «Akten» (sbx_1)\nArt: Lauf\nFür: Agentenkonto «Akten»\nCloud: {CLOUD}\n")
    );
    assert_eq!(asked(&world), 0);
}

#[test]
fn the_json_keys_come_in_the_order_of_the_plan() {
    let world = sandbox();
    world.http.post(&whoami_url(), reply(200, hub_answer()));
    let line = serde_json::to_string(&world.app().whoami(false)).unwrap();
    let keys = [
        "\"environment\":",
        "\"kind\":",
        "\"cloud\":",
        "\"person\":",
        "\"agent\":",
        "\"sandbox\":",
        "\"device\":",
        "\"icm\":",
        "\"harness\":",
    ];
    let at: Vec<usize> = keys.iter().map(|k| line.find(k).unwrap()).collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "{line}");
}

#[test]
fn a_person_in_a_sandbox_is_named_with_mail() {
    let world = sandbox();
    world.http.post(
        &whoami_url(),
        reply(
            200,
            json!({"data": {"kind": "person", "sandbox": {"id": "sbx_2", "name": "Anna"},
                "person": {"name": "Anna Muster", "email": "anna@test.invalid"}, "agent": null,
                "harness": "claude", "cloud": {"origin": CLOUD}}})
            .to_string(),
        ),
    );
    let who = world.app().whoami(false);
    assert_eq!(who.kind.as_deref(), Some("person"));
    let text = whoami::text(&who);
    assert!(text.contains("Art: Person\n"), "{text}");
    assert!(
        text.contains("Für: Anna Muster (anna@test.invalid)\n"),
        "{text}"
    );
}

#[test]
fn offline_in_a_sandbox_never_calls_and_shows_the_local_part() {
    let world = sandbox();
    world.http.post(&whoami_url(), reply(200, hub_answer()));
    let who = world.app().whoami(true);
    assert!(world.http.sent().is_empty());
    assert_eq!(who.environment, Environment::Sandbox);
    assert_eq!(who.cloud.origin.as_deref(), Some(URL));
    assert_eq!(who.cloud.state, None);
    assert_eq!(who.kind, None);
    assert_eq!(asked(&world), 0);
    let text = whoami::text(&who);
    assert!(text.starts_with("Umgebung: Sandbox\n"), "{text}");
    assert!(text.contains(URL), "{text}");
}

#[test]
fn an_unreachable_hub_gives_unreachable_and_the_local_part() {
    let world = sandbox();
    // No route: the fake answers like a pod without network.
    let who = world.app().whoami(false);
    assert_eq!(who.cloud.state, Some(CloudState::Unreachable));
    assert_eq!(who.cloud.origin.as_deref(), Some(URL));
    assert_eq!(who.environment, Environment::Sandbox);
    let text = whoami::text(&who);
    assert!(text.contains("nicht erreichbar"), "{text}");
    assert_eq!(
        text.lines().filter(|l| l.starts_with("Cloud:")).count(),
        1,
        "{text}"
    );
    assert_eq!(asked(&world), 0);
}

#[test]
fn a_hub_without_the_tool_whoami_says_so_in_one_line() {
    let world = sandbox();
    world.http.post(
        &whoami_url(),
        reply(
            404,
            r#"{"error": {"code": "unknown_tool", "message": "Unbekanntes Werkzeug."}}"#,
        ),
    );
    let who = world.app().whoami(false);
    assert_eq!(who.cloud.state, Some(CloudState::Connected));
    assert_eq!(who.kind, None);
    let text = whoami::text(&who);
    assert!(
        text.contains("Der Hub kennt `whoami` noch nicht.\n"),
        "{text}"
    );
}

#[test]
fn a_sandbox_without_an_access_file_is_not_connected_and_calls_nothing() {
    let world = World::new();
    world
        .env
        .set_var("HUB_DIR", world.dir.path().join("none").to_str().unwrap());
    let who = world.app().whoami(false);
    assert!(world.http.sent().is_empty());
    assert_eq!(who.environment, Environment::Sandbox);
    assert_eq!(who.cloud.state, Some(CloudState::NotConnected));
    assert_eq!(who.cloud.origin, None);
    assert_eq!(asked(&world), 0);
    let text = whoami::text(&who);
    assert!(text.contains("access.json"), "{text}");
}

#[test]
fn a_broken_access_file_is_unreachable_and_calls_nothing() {
    let world = sandbox();
    let dir = PathBuf::from(world.env.var("HUB_DIR").unwrap());
    std::fs::write(dir.join("access.json"), "not json").unwrap();
    let who = world.app().whoami(false);
    assert!(world.http.sent().is_empty());
    assert_eq!(who.cloud.state, Some(CloudState::Unreachable));
    assert_eq!(asked(&world), 0);
}

#[test]
fn a_refused_key_is_revoked() {
    let world = sandbox();
    world.http.post(&whoami_url(), reply(401, ""));
    let who = world.app().whoami(false);
    assert_eq!(who.cloud.state, Some(CloudState::Revoked));
}

#[test]
fn in_a_sandbox_the_icm_is_the_one_around_the_current_folder() {
    let world = sandbox();
    let icm = icm_folder(world.dir.path(), "_system/icm.toml");
    let deep = icm.join("a").join("b");
    std::fs::create_dir_all(&deep).unwrap();
    *world.env.cwd.lock().unwrap() = Some(deep);
    let who = world.app().whoami(true);
    let value = as_json(&who);
    assert_eq!(
        value["icm"],
        json!({"name": "muster", "version": "1.2.0", "path": icm.to_str().unwrap()})
    );
    let text = whoami::text(&who);
    assert!(
        text.contains(&format!("Workspace: muster 1.2.0 ({})\n", icm.display())),
        "{text}"
    );
}

#[test]
fn in_a_sandbox_the_icm_at_the_top_of_the_folder_counts_too() {
    let world = sandbox();
    let icm = icm_folder(world.dir.path(), "icm.toml");
    *world.env.cwd.lock().unwrap() = Some(icm.clone());
    let who = world.app().whoami(true);
    assert_eq!(who.icm.as_ref().map(|i| i.path.clone()), Some(icm));
}

#[test]
fn in_a_sandbox_outside_an_icm_the_icm_is_null() {
    let world = sandbox();
    // An ICM chosen with `workspace use` does not count in a sandbox.
    world.icm(SPEC_EXAMPLE);
    let outside = world.dir.path().join("elsewhere");
    std::fs::create_dir_all(&outside).unwrap();
    *world.env.cwd.lock().unwrap() = Some(outside);
    let who = world.app().whoami(true);
    assert_eq!(as_json(&who)["icm"], Value::Null);
}

/// Nobody chose a folder there: only a manifest marks an ICM.
#[test]
fn in_a_sandbox_a_folder_without_a_manifest_is_no_icm() {
    let world = sandbox();
    let icm = icm_folder(world.dir.path(), "icm.toml");
    let inner = icm.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    *world.env.cwd.lock().unwrap() = Some(inner.clone());
    // The one further up counts, not the folder itself, broken or without one.
    let found = |world: &World| world.app().whoami(true).icm.map(|i| i.path);
    assert_eq!(found(&world), Some(icm.clone()));
    std::fs::write(inner.join("icm.toml"), "schema = ").unwrap();
    assert_eq!(found(&world), Some(icm.clone()));
    std::fs::remove_file(icm.join("icm.toml")).unwrap();
    assert_eq!(found(&world), None);
}

#[test]
fn in_a_sandbox_the_version_of_the_icm_may_come_from_its_file() {
    let world = sandbox();
    let icm = icm_folder(world.dir.path(), "_system/icm.toml");
    std::fs::write(icm.join("VERSION"), "1.4.0\n").unwrap();
    *world.env.cwd.lock().unwrap() = Some(icm.join("_system"));
    let version = || as_json(&world.app().whoami(true))["icm"]["version"].clone();
    assert_eq!(version(), json!("1.2.0"), "the one in the manifest wins");
    let without = "schema = 1\n[icm]\nname = \"muster\"\n";
    std::fs::write(icm.join("_system/icm.toml"), without).unwrap();
    assert_eq!(version(), json!("1.4.0"));
}

#[test]
fn in_a_sandbox_inside_system_the_icm_is_the_folder_above() {
    let world = sandbox();
    let icm = icm_folder(world.dir.path(), "_system/icm.toml");
    let below = icm.join("_system").join("setup");
    std::fs::create_dir_all(&below).unwrap();
    // As the folder names itself, and as the ICM above does.
    std::fs::write(icm.join("_system/VERSION"), "9.9.9\n").unwrap();
    std::fs::write(icm.join("VERSION"), "1.4.0\n").unwrap();
    let without = "schema = 1\n[icm]\nname = \"muster\"\n";
    std::fs::write(icm.join("_system/icm.toml"), without).unwrap();
    for inside in [icm.join("_system"), below] {
        *world.env.cwd.lock().unwrap() = Some(inside);
        assert_eq!(
            as_json(&world.app().whoami(true))["icm"],
            json!({"name": "muster", "version": "1.4.0", "path": icm.to_str().unwrap()})
        );
    }
}

// The device.

#[test]
fn a_device_without_sign_in_is_kind_none_and_calls_nothing() {
    let world = World::new();
    let who = world.app().whoami(false);
    assert!(world.http.sent().is_empty());
    assert_eq!(
        as_json(&who),
        json!({
            "environment": "device",
            "kind": "none",
            "cloud": {"origin": null, "state": "not_connected"},
            "person": null,
            "agent": null,
            "sandbox": null,
            "device": {"id": null, "name": "annas-macbook"},
            "icm": null,
            "harness": null
        })
    );
    let text = whoami::text(&who);
    assert_eq!(
        text,
        "Umgebung: Gerät «annas-macbook»\nArt: Keine Anmeldung\nCloud: nicht verbunden\n"
    );
}

#[test]
fn a_device_signed_in_in_the_browser_is_an_app_for_its_person() {
    let world = World::new();
    device_connected(&world);
    world.http.post(
        &format!("{CLOUD}/api/auth/refresh"),
        reply(
            200,
            r#"{"access_token":"at-made-up","refresh_token":"refresh-new"}"#,
        ),
    );
    world.http.get(
        &format!("{CLOUD}/api/me"),
        reply(
            200,
            r#"{"name":"Anna Muster","email":"anna@test.invalid","device":{"id":"dev_1","name":"Annas MacBook","kind":"laptop","credential":"app"}}"#,
        ),
    );
    let who = world.app().whoami(false);
    let value = as_json(&who);
    assert_eq!(value["kind"], json!("app"));
    assert_eq!(
        value["cloud"],
        json!({"origin": CLOUD, "state": "connected"})
    );
    assert_eq!(
        value["person"],
        json!({"name": "Anna Muster", "email": "anna@test.invalid"})
    );
    assert_eq!(
        value["device"],
        json!({"id": "dev_1", "name": "Annas MacBook"})
    );
    let text = whoami::text(&who);
    assert!(
        text.starts_with(
            "Umgebung: Gerät «Annas MacBook»\nArt: App\nFür: Anna Muster (anna@test.invalid)\n"
        ),
        "{text}"
    );
    // The token went only to the cloud that issued it.
    assert!(world.http.sent().iter().all(|s| s.url.starts_with(CLOUD)));
}

#[test]
fn a_device_connected_by_code_is_a_runner() {
    let world = World::new();
    device_connected(&world);
    world.http.post(
        &format!("{CLOUD}/api/auth/refresh"),
        reply(
            200,
            r#"{"runner_token":"rt-made-up","refresh_token":"refresh-new"}"#,
        ),
    );
    let who = world.app().whoami(false);
    assert_eq!(who.kind.as_deref(), Some("runner"));
    assert_eq!(who.cloud.state, Some(CloudState::Connected));
    assert!(whoami::text(&who).contains("Art: Runner\n"));
}

#[test]
fn a_device_whose_cloud_is_unreachable_keeps_exit_0_with_one_line() {
    let world = World::new();
    device_connected(&world);
    let who = world.app().whoami(false);
    assert_eq!(who.cloud.state, Some(CloudState::Unreachable));
    assert_eq!(who.cloud.origin.as_deref(), Some(CLOUD));
    let text = whoami::text(&who);
    assert!(text.contains("nicht erreichbar"), "{text}");
}

#[test]
fn a_revoked_device_says_so() {
    let world = World::new();
    device_connected(&world);
    world.http.post(
        &format!("{CLOUD}/api/auth/refresh"),
        reply(401, r#"{"error":"revoked"}"#),
    );
    let who = world.app().whoami(false);
    assert_eq!(who.cloud.state, Some(CloudState::Revoked));
}

#[test]
fn offline_on_a_device_never_calls_and_never_asks_the_keychain() {
    let world = World::new();
    device_connected(&world);
    let before = asked(&world);
    let who = world.app().whoami(true);
    assert!(world.http.sent().is_empty());
    assert_eq!(asked(&world), before);
    assert_eq!(who.environment, Environment::Device);
    assert_eq!(who.cloud.origin.as_deref(), Some(CLOUD));
    assert_eq!(who.cloud.state, None);
    assert_eq!(
        who.device.as_ref().map(|d| d.name.as_str()),
        Some("annas-macbook")
    );
}

#[test]
fn on_a_device_the_icm_is_the_chosen_one_with_its_tools() {
    let world = World::new();
    let folder = world.icm(SPEC_EXAMPLE);
    let who = world.app().whoami(false);
    let icm = who.icm.as_ref().unwrap();
    assert_eq!(icm.name, "Muster Bau");
    assert_eq!(icm.version.as_deref(), Some("1.2.0"));
    assert_eq!(icm.path, std::fs::canonicalize(&folder).unwrap());
    let text = whoami::text(&who);
    assert!(text.contains("Workspace: Muster Bau 1.2.0 ("), "{text}");
    // icm-pim comes with the ICM and needs no sign-in: ready. bexio and
    // Twenty CRM are not installed: open.
    assert!(text.contains("Werkzeuge: 1 bereit, 2 offen\n"), "{text}");
}

#[test]
fn on_a_device_a_chosen_icm_without_a_manifest_counts_and_no_tools_are_told() {
    let world = World::new();
    let folder = world.dir.path().join("muster-bau");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = world.app().use_icm(&folder).unwrap().path;
    let who = world.app().whoami(false);
    let text = whoami::text(&who);
    assert!(
        text.contains(&format!("Workspace: muster-bau ({})\n", folder.display())),
        "{text}"
    );
    assert!(!text.contains("Werkzeuge"), "{text}");
    assert_eq!(as_json(&who)["icm"]["version"], Value::Null);

    std::fs::write(folder.join("VERSION"), "1.4.0\n").unwrap();
    let who = world.app().whoami(true);
    assert_eq!(as_json(&who)["icm"]["version"], json!("1.4.0"));
    let text = whoami::text(&who);
    assert!(text.contains("Workspace: muster-bau 1.4.0 ("), "{text}");
}

#[test]
fn offline_on_a_device_the_icm_comes_without_asking_its_tools() {
    let world = World::new();
    world.icm(SPEC_EXAMPLE);
    let who = world.app().whoami(true);
    assert!(world.http.sent().is_empty());
    assert!(who.icm.is_some());
    assert!(!whoami::text(&who).contains("Werkzeuge"));
}

#[test]
fn a_404_unknown_tool_without_a_sentence_still_says_the_hub_does_not_know_whoami() {
    let world = sandbox();
    world.http.post(
        &whoami_url(),
        reply(404, r#"{"error": {"code": "unknown_tool"}}"#),
    );
    let who = world.app().whoami(false);
    assert_eq!(who.cloud.state, Some(CloudState::Connected));
    let text = whoami::text(&who);
    assert!(
        text.contains("Der Hub kennt `whoami` noch nicht.\n"),
        "{text}"
    );
}

#[test]
fn a_control_character_in_the_path_of_the_icm_does_not_reach_the_terminal() {
    let world = sandbox();
    let mut who = world.app().whoami(true);
    who.icm = Some(whoami::Icm {
        name: "muster".into(),
        version: None,
        path: PathBuf::from("/x/\u{1b}[31mrot\r"),
    });
    let text = whoami::text(&who);
    assert!(text.contains("Workspace: muster (/x/rot)\n"), "{text}");
}
