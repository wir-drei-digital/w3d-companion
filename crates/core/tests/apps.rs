//! Following a version of an app: how long, and what a Hub that is away for a
//! moment does to it. The commands themselves run in `crates/cli/tests/apps.rs`.
mod common;

use common::{reply, Reply, World};
use serde_json::json;
use std::time::Duration;
use w3d_core::apps::{Follow, Request};
use w3d_core::ports::Method;

const URL: &str = "http://hub.test.invalid";

fn status(state: &str) -> Reply {
    let answer = json!({"data": {
        "app": {
            "id": "app_1", "name": "ferien", "title": "Ferien", "state": "running",
            "address": "https://ferien.muster.example.com",
            "repository": "https://git.cloud.example.com/app_1.git", "live": null
        },
        "versions": [{"number": 2, "commit": "a", "state": state, "failure": null}]
    }});
    reply(200, answer.to_string().into_bytes())
}

/// A sandbox whose `w3d` has a key for the Hub.
fn sandbox() -> World {
    let world = World::new();
    let hub = world.dir.path().join("hub");
    std::fs::create_dir_all(&hub).unwrap();
    std::fs::write(
        hub.join("access.json"),
        json!({"url": URL, "key": "pod-key-made-up-for-the-test"}).to_string(),
    )
    .unwrap();
    world.env.set_var("HUB_DIR", hub.to_str().unwrap());
    world
}

/// `w3d app back 2` with these answers of `app_status`: code, stdout, stderr.
fn back(answers: Vec<Reply>, limit: Duration) -> (u8, String, String) {
    let world = sandbox();
    let on = |tool: &str, replies| {
        let url = format!("{URL}/pod/v1/tools/{tool}");
        world.http.on(Method::Post, &url, replies);
    };
    on(
        "app_back",
        vec![reply(200, br#"{"data": {"version": 2}}"#.to_vec())],
    );
    on("app_status", answers);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = world
        .app()
        .with_follow(Follow {
            every: Duration::from_millis(5),
            limit,
        })
        .app_command(
            &Request::Back {
                name: Some("ferien".into()),
                version: 2,
                confirm: false,
                wait: true,
            },
            false,
            &mut out,
            &mut err,
        );
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (code, text(out), text(err))
}

#[test]
fn a_hub_that_restarts_meanwhile_does_not_end_the_wait() {
    let (code, out, err) = back(
        vec![
            status("starting"),
            Reply::Offline,
            reply(502, b"<html>".to_vec()),
            status("starting"),
            status("live"),
        ],
        Duration::from_secs(30),
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "Version 2 startet wieder. Die Daten bleiben, wie sie sind.\nVersion 2: startet.\nVersion 2 ist live: https://ferien.muster.example.com\n"
    );
    assert_eq!(err, "");
}

#[test]
fn the_wait_has_an_end_and_says_that_the_version_goes_on() {
    let (code, _, err) = back(vec![status("starting")], Duration::from_millis(40));
    assert_eq!(code, 4);
    assert!(err.contains("noch unterwegs"), "{err}");
    assert!(err.contains("w3d app status ferien"), "{err}");

    let (code, _, err) = back(vec![Reply::Offline], Duration::from_millis(40));
    assert_eq!(code, 3);
    assert!(err.contains("nicht erreichbar"), "{err}");
    assert!(err.contains("w3d app status ferien"), "{err}");
}

#[test]
fn an_answer_that_ends_the_wait_says_that_the_version_was_accepted() {
    let refused = json!({"error": {"code": "refused", "message": "Diese App gibt es nicht."}});
    // Without a pause for the limit: these end the wait at once.
    for (last, expected) in [
        (reply(422, refused.to_string().into_bytes()), 1),
        (reply(200, br#"{"data": {"app": {}}}"#.to_vec()), 3),
    ] {
        let (code, _, err) = back(vec![status("starting"), last], Duration::from_secs(3600));
        assert_eq!(code, expected, "{err}");
        assert!(err.contains("Version 2 ist angenommen."), "{err}");
        assert!(err.contains("w3d app status ferien"), "{err}");
    }
}

#[test]
fn without_git_no_app_is_created() {
    let world = sandbox();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = world.app().app_command(
        &Request::Create {
            name: "ferien".into(),
            title: "Ferien".into(),
        },
        false,
        &mut out,
        &mut err,
    );
    let err = String::from_utf8(err).unwrap();
    assert_eq!(code, 1, "{err}");
    assert_eq!(err, "Auf diesem Rechner fehlt git. Angelegt ist nichts.\n");
    assert!(world.http.sent().is_empty());
}
