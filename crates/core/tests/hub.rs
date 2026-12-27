//! The access file of a sandbox and one call of a tool at the pod route.
mod common;

use common::{reply, World};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use w3d_core::hub::{self, Environment, HubError, Local};

const KEY: &str = "pod-key-made-up-for-the-test";
const URL: &str = "http://hub.test.invalid";

fn tool_url(name: &str) -> String {
    format!("{URL}/pod/v1/tools/{name}")
}

/// A world in a sandbox: `HUB_DIR` names a folder with an access file.
fn sandbox() -> (World, PathBuf) {
    let world = World::new();
    let dir = world.dir.path().join("hub");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("access.json"),
        json!({"url": format!("{URL}/"), "key": KEY}).to_string(),
    )
    .unwrap();
    world.env.set_var("HUB_DIR", dir.to_str().unwrap());
    (world, dir)
}

fn header(sent: &common::Sent, name: &str) -> Option<String> {
    sent.headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
}

#[test]
fn a_sandbox_is_known_by_hub_dir_or_by_var_wb() {
    let world = World::new();
    assert_eq!(hub::environment(&world.env), Environment::Device);
    world.env.set_var("HUB_DIR", "/somewhere");
    assert_eq!(hub::environment(&world.env), Environment::Sandbox);
    world.env.unset_var("HUB_DIR");
    world
        .env
        .dirs
        .lock()
        .unwrap()
        .push(PathBuf::from("/var/wb"));
    assert_eq!(hub::environment(&world.env), Environment::Sandbox);
    assert_eq!(hub::hub_dir(&world.env), PathBuf::from("/var/wb/hub"));
}

#[test]
fn access_reads_url_and_key_without_a_trailing_slash() {
    let (world, _) = sandbox();
    let access = hub::access(&world.env).unwrap();
    assert_eq!(access.url, URL);
    assert_eq!(access.key.expose(), KEY);
    assert_eq!(access.session, None);
    assert_eq!(access.run, None);
}

#[test]
fn access_without_the_file_is_bad_access_with_the_sentence() {
    let (world, dir) = sandbox();
    std::fs::remove_file(dir.join("access.json")).unwrap();
    let error = hub::access(&world.env).unwrap_err();
    assert!(matches!(error, HubError::BadAccess(_)), "{error:?}");
    assert!(error.message().contains("access.json fehlt"), "{error}");
    assert_eq!(error.exit_code(), 3);
}

#[test]
fn access_that_is_not_json_is_bad_access() {
    let (world, dir) = sandbox();
    std::fs::write(dir.join("access.json"), "nicht json").unwrap();
    let error = hub::access(&world.env).unwrap_err();
    assert!(matches!(error, HubError::BadAccess(_)), "{error:?}");
    assert_eq!(error.exit_code(), 3);
}

#[test]
fn access_with_a_url_without_http_is_bad_access_and_names_no_key() {
    let (world, dir) = sandbox();
    for content in [
        json!({"url": "hub.test", "key": KEY}),
        json!({"url": "ftp://hub.test", "key": KEY}),
        json!({"url": URL, "key": ""}),
        json!({"url": URL}),
        json!(["no", "object"]),
    ] {
        std::fs::write(dir.join("access.json"), content.to_string()).unwrap();
        let error = hub::access(&world.env).unwrap_err();
        assert!(matches!(error, HubError::BadAccess(_)), "{error:?}");
        assert!(!format!("{error:?} {error}").contains(KEY));
    }
    std::fs::write(
        dir.join("access.json"),
        json!({"url": "hub.test", "key": KEY}).to_string(),
    )
    .unwrap();
    assert!(hub::access(&world.env)
        .unwrap_err()
        .message()
        .contains("ungültig"));
}

#[test]
fn access_names_the_run_runs_json_holds_for_the_session() {
    let (world, dir) = sandbox();
    std::fs::write(dir.join("runs.json"), r#"{"ses_run": "run_1"}"#).unwrap();
    world.env.set_var("W3D_SESSION", "ses_run");
    let access = hub::access(&world.env).unwrap();
    assert_eq!(access.session.as_deref(), Some("ses_run"));
    assert_eq!(access.run.as_deref(), Some("run_1"));

    world.env.set_var("W3D_SESSION", "ses_person");
    let access = hub::access(&world.env).unwrap();
    assert_eq!(access.session.as_deref(), Some("ses_person"));
    assert_eq!(access.run, None);

    std::fs::remove_file(dir.join("runs.json")).unwrap();
    world.env.set_var("W3D_SESSION", "ses_run");
    assert_eq!(hub::access(&world.env).unwrap().run, None);
}

#[test]
fn the_debug_text_of_access_hides_the_key() {
    let (world, _) = sandbox();
    let access = hub::access(&world.env).unwrap();
    let text = format!("{access:?}");
    assert!(!text.contains(KEY), "{text}");
    assert!(text.contains(URL), "{text}");
}

#[test]
fn a_call_sends_key_session_and_run_with_a_timeout_of_120_s() {
    let (world, dir) = sandbox();
    std::fs::write(dir.join("runs.json"), r#"{"ses_run": "run_1"}"#).unwrap();
    world.env.set_var("W3D_SESSION", "ses_run");
    world.http.post(
        &tool_url("list_mail"),
        reply(200, r#"{"data": {"mails": []}}"#),
    );
    let data = world.app().hub_tool("list_mail", json!({})).unwrap();
    assert_eq!(data, json!({"mails": []}));
    let sent = world.http.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].url, tool_url("list_mail"));
    assert_eq!(
        header(&sent[0], "authorization").as_deref(),
        Some(format!("Bearer {KEY}").as_str())
    );
    assert_eq!(
        header(&sent[0], "x-w3d-session").as_deref(),
        Some("ses_run")
    );
    assert_eq!(header(&sent[0], "x-w3d-run").as_deref(), Some("run_1"));
    assert_eq!(sent[0].timeout, Some(std::time::Duration::from_secs(120)));
}

#[test]
fn a_call_without_a_session_sends_neither_session_nor_run() {
    let (world, _) = sandbox();
    world
        .http
        .post(&tool_url("contacts"), reply(200, r#"{"data": {}}"#));
    world.app().hub_tool("contacts", json!({})).unwrap();
    let sent = &world.http.sent()[0];
    assert_eq!(header(sent, "x-w3d-session"), None);
    assert_eq!(header(sent, "x-w3d-run"), None);
}

#[test]
fn null_values_leave_the_body_and_false_stays() {
    let (world, _) = sandbox();
    world
        .http
        .post(&tool_url("create_draft"), reply(200, r#"{"data": {}}"#));
    world
        .app()
        .hub_tool(
            "create_draft",
            json!({"reply_to": "INBOX/1", "reply_all": null, "quote": false, "to": null}),
        )
        .unwrap();
    let body: Value = serde_json::from_str(world.http.sent()[0].body.as_deref().unwrap()).unwrap();
    assert_eq!(body, json!({"reply_to": "INBOX/1", "quote": false}));
}

#[test]
fn a_401_is_refused_with_the_sentence_about_the_key() {
    let (world, _) = sandbox();
    world.http.post(
        &tool_url("list_mail"),
        reply(401, r#"{"error": {"message": "anders"}}"#),
    );
    let error = world.app().hub_tool("list_mail", json!({})).unwrap_err();
    assert_eq!(error, HubError::Refused(hub::KEY_REFUSED.into()));
    assert_eq!(error.exit_code(), 1);
}

#[test]
fn a_400_404_or_422_with_a_message_is_refused_with_that_message() {
    for status in [400, 404, 422] {
        let (world, _) = sandbox();
        world.http.post(
            &tool_url("list_mail"),
            reply(
                status,
                r#"{"error": {"code": "refused", "message": "Nein."}}"#,
            ),
        );
        let error = world.app().hub_tool("list_mail", json!({})).unwrap_err();
        assert_eq!(error, HubError::Refused("Nein.".into()), "{status}");
        assert_eq!(error.exit_code(), 1);
    }
}

#[test]
fn a_422_without_a_message_is_exit_3() {
    let (world, _) = sandbox();
    world
        .http
        .post(&tool_url("list_mail"), reply(422, r#"{"error": {}}"#));
    let error = world.app().hub_tool("list_mail", json!({})).unwrap_err();
    assert_eq!(error.exit_code(), 3);
    assert!(error.message().contains("nicht wie erwartet"), "{error}");
}

#[test]
fn a_500_and_no_network_are_unreachable() {
    let (world, _) = sandbox();
    world
        .http
        .post(&tool_url("list_mail"), reply(500, "<html>kaputt</html>"));
    let error = world.app().hub_tool("list_mail", json!({})).unwrap_err();
    assert!(matches!(error, HubError::Unreachable(_)), "{error:?}");
    assert_eq!(
        error.message(),
        "Der Hub antwortet nicht wie erwartet (Status 500)."
    );

    let error = world.app().hub_tool("contacts", json!({})).unwrap_err();
    assert_eq!(error, HubError::Unreachable(hub::UNREACHABLE.into()));
    assert_eq!(error.exit_code(), 3);
}

#[test]
fn an_answer_without_data_is_exit_3() {
    let (world, _) = sandbox();
    world
        .http
        .post(&tool_url("list_mail"), reply(200, r#"["not", "data"]"#));
    let error = world.app().hub_tool("list_mail", json!({})).unwrap_err();
    assert_eq!(error, HubError::Unreachable(hub::ODD.into()));
}

#[test]
fn in_a_sandbox_the_call_never_asks_the_keychain_nor_falls_back_to_the_device() {
    let (world, dir) = sandbox();
    world
        .http
        .post(&tool_url("contacts"), reply(200, r#"{"data": {}}"#));
    world.app().hub_tool("contacts", json!({})).unwrap();
    std::fs::remove_file(dir.join("access.json")).unwrap();
    let error = world.app().hub_tool("contacts", json!({})).unwrap_err();
    assert!(matches!(error, HubError::BadAccess(_)));
    assert_eq!(world.secrets.asked.load(Ordering::SeqCst), 0);
    assert_eq!(world.http.sent().len(), 1);
}

#[test]
fn a_sandbox_by_var_wb_without_an_access_file_is_exit_3_not_the_device() {
    let world = World::new();
    world
        .env
        .dirs
        .lock()
        .unwrap()
        .push(PathBuf::from("/var/wb"));
    let error = world.app().hub_tool("contacts", json!({})).unwrap_err();
    assert!(matches!(error, HubError::BadAccess(_)), "{error:?}");
    let file = PathBuf::from("/var/wb").join("hub").join("access.json");
    assert!(error
        .message()
        .contains(&format!("{} fehlt", file.display())));
    assert_eq!(world.http.sent().len(), 0);
    assert_eq!(world.secrets.asked.load(Ordering::SeqCst), 0);
}

#[test]
fn on_a_device_the_call_is_refused_for_now() {
    let world = World::new();
    let error = world.app().hub_tool("contacts", json!({})).unwrap_err();
    assert_eq!(error, HubError::Refused(hub::ON_DEVICE.into()));
    assert_eq!(world.http.sent().len(), 0);
}

#[test]
fn in_a_sandbox_the_local_commands_answer_with_their_sentence() {
    let (world, _) = sandbox();
    assert_eq!(
        hub::refuse_local(&world.env, Local::Cloud),
        Some(hub::NO_SIGN_IN)
    );
    assert_eq!(
        hub::refuse_local(&world.env, Local::Tools),
        Some(hub::FIXED_TOOLS)
    );
    let device = World::new();
    assert_eq!(hub::refuse_local(&device.env, Local::Cloud), None);
    assert_eq!(hub::refuse_local(&device.env, Local::Tools), None);
    assert_eq!(world.secrets.asked.load(Ordering::SeqCst), 0);
}

#[test]
fn a_404_unknown_tool_is_its_own_refusal_with_exit_1() {
    let (world, _) = sandbox();
    world.http.post(
        &tool_url("whoami"),
        reply(
            404,
            r#"{"error": {"code": "unknown_tool", "message": "Unbekanntes Werkzeug."}}"#,
        ),
    );
    let error = world.app().hub_tool("whoami", json!({})).unwrap_err();
    assert_eq!(
        error,
        HubError::UnknownTool(Some("Unbekanntes Werkzeug.".into()))
    );
    assert_eq!(error.exit_code(), 1);
    assert_eq!(error.message(), "Unbekanntes Werkzeug.");
}
