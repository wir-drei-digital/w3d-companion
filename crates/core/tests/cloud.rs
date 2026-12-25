mod common;

use common::*;
use w3d_core::cloud::{origin, CloudStatus, Credential, Poll, ACCOUNT, SERVICE};
use w3d_core::ports::Method;

const HUB: &str = "https://muster.wirdrei.cloud";
const REFRESH: &str = "refresh-AAA";

fn start(world: &World) {
    world.http.post(
        &format!("{HUB}/api/auth/device/start"),
        reply(
            200,
            r#"{"user_code":"ABCD-EFGH","device_code":"dev-123","expires_in":600,"interval":5}"#,
        ),
    );
}

fn poll_url() -> String {
    format!("{HUB}/api/auth/device/poll")
}

fn connected(world: &World) -> w3d_core::App {
    start(world);
    world.http.post(
        &poll_url(),
        reply(200, format!(r#"{{"runner_token":"rt","refresh_token":"{REFRESH}","device_id":"d1","expires_at":"x","run_id":"run_1"}}"#)),
    );
    let app = world.app();
    app.cloud_connect(HUB).unwrap();
    assert_eq!(
        app.cloud_poll().unwrap(),
        Poll::Connected {
            origin: HUB.into(),
            credential: Some(Credential::Runner)
        }
    );
    app
}

fn files_under(dir: &std::path::Path) -> String {
    let mut all = String::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = entry.path();
        if p.is_dir() {
            all.push_str(&files_under(&p));
        } else {
            all.push_str(&String::from_utf8_lossy(
                &std::fs::read(&p).unwrap_or_default(),
            ));
        }
    }
    all
}

#[test]
fn only_https_or_localhost_counts_as_a_cloud() {
    assert_eq!(
        origin("https://x.wirdrei.cloud").unwrap(),
        "https://x.wirdrei.cloud"
    );
    assert_eq!(
        origin("https://x.wirdrei.cloud/").unwrap(),
        "https://x.wirdrei.cloud"
    );
    assert_eq!(
        origin("http://localhost:4000").unwrap(),
        "http://localhost:4000"
    );
    for bad in [
        "http://x.wirdrei.cloud",
        "https://x.wirdrei.cloud/sign-in",
        "https://x.wirdrei.cloud/?a=1",
        "https://user:pw@x.wirdrei.cloud",
        "ftp://x.wirdrei.cloud",
        "x.wirdrei.cloud/sign-in",
    ] {
        assert!(origin(bad).is_err(), "{bad}");
    }
}

#[test]
fn an_address_without_scheme_means_https() {
    assert_eq!(
        origin("x.wirdrei.cloud").unwrap(),
        "https://x.wirdrei.cloud"
    );
    assert_eq!(
        origin("  x.wirdrei.cloud/ ").unwrap(),
        "https://x.wirdrei.cloud"
    );
    assert_eq!(origin("localhost:4000").unwrap(), "https://localhost:4000");
}

#[test]
fn connect_starts_a_device_login_and_returns_code_and_wait() {
    let world = World::new();
    start(&world);
    let started = world.app().cloud_connect(HUB).unwrap();
    assert_eq!(started.user_code, "ABCD-EFGH");
    assert_eq!(started.interval, 5);
    assert_eq!(started.expires_in, 600);
    assert_eq!(started.verify_url, format!("{HUB}/connect/device"));
    let sent = world.http.sent();
    assert_eq!(sent[0].method, Method::Post);
    assert!(sent[0].body.as_deref().unwrap().contains("client_name"));
    // The device code stays inside.
    assert!(!serde_json::to_string(&started).unwrap().contains("dev-123"));
}

#[test]
fn poll_waits_slows_down_stores_or_expires() {
    let world = World::new();
    start(&world);
    world.http.on(
        Method::Post,
        &poll_url(),
        vec![
            reply(202, r#"{"status":"pending"}"#),
            reply(429, r#"{"status":"slow_down","interval":10}"#),
            reply(200, format!(r#"{{"runner_token":"rt","refresh_token":"{REFRESH}","device_id":"d1","expires_at":"x","run_id":"run_1"}}"#)),
        ],
    );
    let app = world.app();
    app.cloud_connect(HUB).unwrap();
    assert_eq!(app.cloud_poll().unwrap(), Poll::Waiting { interval: 5 });
    assert_eq!(app.cloud_poll().unwrap(), Poll::Waiting { interval: 10 });
    assert_eq!(
        app.cloud_poll().unwrap(),
        Poll::Connected {
            origin: HUB.into(),
            credential: Some(Credential::Runner)
        }
    );

    let stored = world.secrets.value(SERVICE, ACCOUNT).unwrap();
    assert!(stored.contains(REFRESH) && stored.contains(HUB));
    let config = std::fs::read_to_string(world.env.home.join("config/w3d/config.json")).unwrap();
    assert!(config.contains(HUB));
    // No token in any file.
    let files = files_under(&world.env.home);
    assert!(
        !files.contains(REFRESH) && !files.contains("rt\""),
        "{files}"
    );
}

#[test]
fn slow_down_without_a_number_still_waits_longer() {
    let world = World::new();
    start(&world);
    world.http.post(&poll_url(), reply(429, ""));
    let app = world.app();
    app.cloud_connect(HUB).unwrap();
    match app.cloud_poll().unwrap() {
        Poll::Waiting { interval } => assert!(interval > 5),
        other => panic!("{other:?}"),
    }
}

#[test]
fn any_other_answer_means_expired() {
    for status in [410, 404, 400] {
        let world = World::new();
        start(&world);
        world.http.post(&poll_url(), reply(status, ""));
        let app = world.app();
        app.cloud_connect(HUB).unwrap();
        assert_eq!(app.cloud_poll().unwrap(), Poll::Expired, "{status}");
        assert!(app.cloud_poll().is_err(), "nothing waits any more");
        assert!(world.secrets.value(SERVICE, ACCOUNT).is_none());
    }
}

#[test]
fn a_code_past_its_time_expires_without_asking() {
    let world = World::new();
    start(&world);
    let app = world.app();
    app.cloud_connect(HUB).unwrap();
    world.env.advance(601);
    assert_eq!(app.cloud_poll().unwrap(), Poll::Expired);
    assert_eq!(world.http.count(&poll_url()), 0);
}

#[test]
fn disconnect_forgets_token_and_address() {
    let world = World::new();
    let app = connected(&world);
    world
        .http
        .post(&format!("{HUB}/api/auth/sign_out"), reply(204, ""));
    world.icm(SPEC_EXAMPLE);
    assert_eq!(app.status().unwrap().cloud.as_deref(), Some(HUB));
    app.cloud_disconnect().unwrap();
    assert!(world.secrets.value(SERVICE, ACCOUNT).is_none());
    assert_eq!(app.cloud_status().unwrap(), CloudStatus::NotConnected);
    assert_eq!(app.status().unwrap().cloud, None);
}

#[test]
fn status_says_not_connected_connected_expired_or_unreachable() {
    let world = World::new();
    assert_eq!(
        world.app().cloud_status().unwrap(),
        CloudStatus::NotConnected
    );

    let app = connected(&world);
    let refresh_url = format!("{HUB}/api/auth/refresh");
    world.http.post(
        &refresh_url,
        reply(
            200,
            r#"{"runner_token":"rt2","refresh_token":"refresh-BBB"}"#,
        ),
    );
    // A connection by code holds a runner: who it is, the cloud does not say.
    assert_eq!(
        app.cloud_status().unwrap(),
        CloudStatus::Connected {
            origin: HUB.into(),
            credential: Some(Credential::Runner),
            person: None,
            device: None,
        }
    );
    // The Hub rotates the token: the new one is kept.
    assert!(world
        .secrets
        .value(SERVICE, ACCOUNT)
        .unwrap()
        .contains("refresh-BBB"));
    assert!(world
        .http
        .sent()
        .last()
        .unwrap()
        .body
        .as_deref()
        .unwrap()
        .contains(REFRESH));

    world.http.post(&refresh_url, Reply::Offline);
    assert!(matches!(
        app.cloud_status().unwrap(),
        CloudStatus::Unreachable { .. }
    ));

    world
        .http
        .post(&refresh_url, reply(401, r#"{"error":"refused"}"#));
    match app.cloud_status().unwrap() {
        CloudStatus::Expired { reason, .. } => assert!(reason.contains("abgelaufen")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_token_never_goes_to_another_address() {
    let world = World::new();
    connected(&world);
    // Someone changes the address in the config.
    let file = world.env.home.join("config/w3d/config.json");
    let text = std::fs::read_to_string(&file)
        .unwrap()
        .replace(HUB, "https://evil.example.com");
    std::fs::write(&file, text).unwrap();
    let app = world.app();
    assert!(matches!(
        app.cloud_status().unwrap(),
        CloudStatus::Expired { .. }
    ));
    app.cloud_icms().unwrap();
    app.cloud_disconnect().unwrap();
    assert!(world.http.sent().iter().all(|s| !s.url.contains("evil")));
}

#[test]
fn cloud_icms_without_a_person_token_is_an_empty_list_with_a_hint() {
    let world = World::new();
    let app = connected(&world);
    world.http.post(
        &format!("{HUB}/api/auth/refresh"),
        reply(200, r#"{"runner_token":"rt2","refresh_token":"r2"}"#),
    );
    let list = app.cloud_icms().unwrap();
    assert!(list.icms.is_empty());
    assert_eq!(list.hints.len(), 1);
    // The sentence says why: a connection by code, and what helps.
    let hint = &list.hints[0].message;
    assert!(hint.contains("Code") && hint.contains("Browser"), "{hint}");
    assert_eq!(world.http.count(&format!("{HUB}/api/icms")), 0);
}

#[test]
fn cloud_icms_reads_the_list_with_an_access_token_and_takes_401_403_calmly() {
    let world = World::new();
    let app = connected(&world);
    world.http.post(
        &format!("{HUB}/api/auth/refresh"),
        reply(200, r#"{"access_token":"at","refresh_token":"r2"}"#),
    );
    let icms = format!("{HUB}/api/icms");
    world.http.get(
        &icms,
        reply(
            200,
            r#"{"data":[{"id":"i1","type":"icm","attributes":{"name":"Muster Bau"}}]}"#,
        ),
    );
    let list = app.cloud_icms().unwrap();
    assert_eq!(list.icms.len(), 1);
    assert_eq!(list.icms[0].name, "Muster Bau");
    let sent = world
        .http
        .sent()
        .into_iter()
        .find(|s| s.url == icms)
        .unwrap();
    assert!(sent
        .headers
        .iter()
        .any(|(k, v)| k == "authorization" && v == "Bearer at"));

    for status in [401, 403] {
        world.http.get(&icms, reply(status, ""));
        let list = app.cloud_icms().unwrap();
        assert!(list.icms.is_empty() && !list.hints.is_empty(), "{status}");
    }
}

#[test]
fn a_renewal_without_a_new_token_is_not_connected() {
    let world = World::new();
    let app = connected(&world);
    world.http.post(
        &format!("{HUB}/api/auth/refresh"),
        reply(200, r#"{"runner_token":"rt2"}"#),
    );
    assert!(matches!(
        app.cloud_status().unwrap(),
        CloudStatus::Unreachable { .. }
    ));
}

/// Whoever comes first makes the folder: the config or the cache here, the
/// lock and the store in tests of their own.
#[cfg(unix)]
#[test]
fn the_folder_of_the_settings_is_only_for_this_user() {
    use std::os::unix::fs::PermissionsExt;
    use w3d_core::config::{dir, Cache, Config};
    type Save = fn(&FakeEnv) -> std::io::Result<()>;
    let saves: [Save; 2] = [
        |env| Config::default().save(env),
        |env| Cache::default().save(env),
    ];
    for save in saves {
        let world = World::new();
        assert!(!dir(&world.env).exists());
        save(&world.env).unwrap();
        let mode = std::fs::metadata(dir(&world.env))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}

/// The store knows what is wrong with it; the cloud part adds no guess of its
/// own, such as the keychain on a system without one.
#[test]
fn a_store_out_of_reach_speaks_for_itself() {
    let world = World::new();
    start(&world);
    world.http.post(
        &poll_url(),
        reply(
            200,
            format!(r#"{{"runner_token":"rt","refresh_token":"{REFRESH}"}}"#),
        ),
    );
    *world.secrets.broken.lock().unwrap() = true;
    let app = world.app();
    app.cloud_connect(HUB).unwrap();
    assert_eq!(app.cloud_poll().unwrap_err().to_string(), STORE_LOCKED);
    assert_eq!(app.cloud_status().unwrap(), CloudStatus::NotConnected);
}

#[test]
fn disconnect_deletes_a_sign_in_it_cannot_read_and_says_the_cloud_was_not_told() {
    let world = World::new();
    let app = connected(&world);
    let refused = "Diese Datei liest w3d nicht.";
    *world.secrets.unreadable.lock().unwrap() = Some(refused.into());
    // Everything else ends with the sentence of the store.
    assert_eq!(app.cloud_status().unwrap_err().to_string(), refused);

    let done = app.cloud_disconnect().unwrap();
    assert!(!done.signed_out);
    let note = done.note.unwrap();
    assert!(note.contains("weiss die Cloud nichts"), "{note}");
    assert!(note.contains("Mein Konto"), "{note}");
    assert!(world.secrets.value(SERVICE, ACCOUNT).is_none(), "deleted");
    assert_eq!(app.cloud_status().unwrap(), CloudStatus::NotConnected);
    assert_eq!(world.http.count(&format!("{HUB}/api/auth/sign_out")), 0);
}

#[test]
fn a_store_that_neither_reads_nor_deletes_keeps_the_connection() {
    let world = World::new();
    let app = connected(&world);
    let refused = "Diese Datei liest w3d nicht.";
    *world.secrets.unreadable.lock().unwrap() = Some(refused.into());
    *world.secrets.undeletable.lock().unwrap() = Some("Sie geht nicht weg.".into());
    let error = app.cloud_disconnect().unwrap_err();
    assert_eq!(error.to_string(), refused, "the reason of the read");
    // Nothing claims to be disconnected while the token is still there.
    assert!(world.secrets.value(SERVICE, ACCOUNT).is_some());
    let config = std::fs::read_to_string(world.env.home.join("config/w3d/config.json")).unwrap();
    assert!(config.contains(HUB), "{config}");
}

/// Without a home the folder of the settings would be a relative one.
#[test]
fn without_a_home_nothing_is_created_and_one_sentence_says_so() {
    use w3d_core::config::{dir, Cache, Config};
    let home = std::path::Path::new("w3d-test-without-a-home");
    let mut world = World::new();
    let icm = world.dir.path().join("icm");
    std::fs::create_dir(&icm).unwrap();
    world.env = FakeEnv::new(home);
    assert!(!dir(&world.env).is_absolute());
    let sentence = Config::load(&world.env).broken.unwrap();
    assert!(sentence.contains("Setz HOME"), "{sentence}");

    // The lock comes before the store, so the store is never asked.
    start(&world);
    world.http.post(
        &poll_url(),
        reply(
            200,
            format!(r#"{{"runner_token":"rt","refresh_token":"{REFRESH}"}}"#),
        ),
    );
    let app = world.app();
    app.cloud_connect(HUB).unwrap();
    assert_eq!(app.cloud_poll().unwrap_err().to_string(), sentence);
    assert_eq!(app.cloud_disconnect().unwrap_err().to_string(), sentence);
    let asked = world
        .secrets
        .asked
        .load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(asked, 0);

    let refused = [
        app.use_icm(&icm).unwrap_err().to_string(),
        Config::default().save(&world.env).unwrap_err().to_string(),
        Cache::default().save(&world.env).unwrap_err().to_string(),
    ];
    for error in refused {
        assert!(error.contains(&sentence), "{error}");
    }
    assert!(!home.exists(), "nothing in the folder of the call");
}

/// Disconnects a machine with this address in the config and this text in the
/// store. No case here has a token for the cloud it is connected to, so nothing
/// may be sent, and all of it has to be forgotten.
fn disconnected(address: Option<&str>, stored: Option<&str>) -> Option<String> {
    use w3d_core::config::{CloudRef, Config};
    let world = World::new();
    let origin = |origin: &str| CloudRef {
        origin: origin.into(),
    };
    let config = Config {
        cloud: address.map(origin),
        ..Config::default()
    };
    config.save(&world.env).unwrap();
    if let Some(stored) = stored {
        let entry = (SERVICE.to_string(), ACCOUNT.to_string());
        let mut store = world.secrets.store.lock().unwrap();
        store.insert(entry, stored.into());
    }
    let done = world.app().cloud_disconnect().unwrap();
    assert!(!done.signed_out);
    assert!(world.http.sent().is_empty(), "{:?}", world.http.sent());
    assert!(world.secrets.value(SERVICE, ACCOUNT).is_none());
    assert_eq!(Config::load(&world.env).cloud, None);
    if let Some(note) = &done.note {
        assert!(note.contains("weiss die Cloud nichts"), "{note}");
        assert!(note.contains("Mein Konto"), "{note}");
        assert!(!note.contains("refresh"), "{note}");
    }
    done.note
}

#[test]
fn disconnect_without_a_trace_of_a_connection_has_nothing_to_say() {
    assert_eq!(disconnected(None, None), None);
}

#[test]
fn disconnect_says_when_the_stored_sign_in_is_gone_or_of_no_use() {
    for (address, stored) in [
        (Some(HUB), None),
        (Some(HUB), Some("")),
        (Some(HUB), Some(r#"{"refresh_token":"refresh-AAA"}"#)),
        (None, Some("refresh-AAA")),
    ] {
        let note = disconnected(address, stored).expect("a note");
        assert!(note.contains("keine brauchbare Anmeldung"), "{note}");
    }
}

#[test]
fn disconnect_says_when_the_stored_sign_in_is_for_another_cloud() {
    let other = "https://cloud.example.com";
    let stored = format!(r#"{{"origin":"{other}","refresh_token":"refresh-AAA"}}"#);
    for address in [Some(HUB), None] {
        let note = disconnected(address, Some(&stored)).expect("a note");
        assert!(note.contains(other), "{address:?}: {note}");
    }
    // An address that is none is not shown.
    let odd = r#"{"origin":"\u001b[31mrot","refresh_token":"refresh-AAA"}"#;
    let note = disconnected(Some(HUB), Some(odd)).expect("a note");
    assert!(!note.contains("[31m"), "{note}");
}
