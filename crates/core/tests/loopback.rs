//! The sign-in at the cloud in the browser: a callback on 127.0.0.1, PKCE with
//! S256, the code redeemed at `POST /api/auth/device/redeem`. The browser is a
//! fake that only records the address; the test plays the browser with plain
//! requests to the listener on 127.0.0.1. No real network.
mod common;

use common::*;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;
use w3d_core::cloud::{CloudStatus, Credential, ACCOUNT, SERVICE};
use w3d_core::loopback::{base64url, bind, challenge, device_name};
use w3d_core::ports::Method;

const HUB: &str = "https://muster.wirdrei.cloud";
const CODE: &str = "code-SECRET-123";
const ACCESS: &str = "access-AAA";
const REFRESH: &str = "refresh-AAA";
const ME: &str = r#"{"name":"Anna Muster","email":"anna@muster.ch","device":{"id":"dev_1","name":"annas-macbook","kind":"desktop","credential":"app"}}"#;

fn redeem_url() -> String {
    format!("{HUB}/api/auth/device/redeem")
}

fn tokens(access: &str, refresh: &str) -> String {
    format!(
        r#"{{"access_token":"{access}","refresh_token":"{refresh}","device_id":"dev_1","expires_at":"2026-12-16T10:15:00Z"}}"#
    )
}

/// The query of the address the app opened in the browser.
fn opened(world: &World) -> url::Url {
    url::Url::parse(&world.browser.last().expect("a browser was opened")).unwrap()
}

fn param(url: &url::Url, name: &str) -> String {
    url.query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

/// One request of the browser to the listener; the whole answer as text.
fn hit(port: u16, target: &str) -> std::io::Result<String> {
    hit_with(port, "GET", target)
}

fn hit_with(port: u16, method: &str, target: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(
        stream,
        "{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    Ok(answer)
}

fn callback(code: &str, state: &str) -> String {
    format!("/callback?code={code}&state={state}")
}

fn port_is_free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// Runs the wait in a thread; the test plays the browser meanwhile.
fn wait_in_thread(
    app: std::sync::Arc<w3d_core::App>,
) -> std::thread::JoinHandle<Result<CloudStatus, w3d_core::Error>> {
    std::thread::spawn(move || app.cloud_browser_wait())
}

/// A connection made in the browser, as `connected` does it for the code.
fn connected_in_browser(world: &World) -> std::sync::Arc<w3d_core::App> {
    world
        .http
        .post(&redeem_url(), reply(200, tokens(ACCESS, REFRESH)));
    world.http.get(&format!("{HUB}/api/me"), reply(200, ME));
    let app = std::sync::Arc::new(world.app());
    let start = app.cloud_browser_start(HUB).unwrap();
    let state = param(&opened(world), "state");
    let waiting = wait_in_thread(app.clone());
    hit(start.port, &callback(CODE, &state)).unwrap();
    waiting.join().unwrap().unwrap();
    app
}

#[test]
fn the_challenge_is_the_s256_of_the_verifier() {
    // RFC 7636, appendix B.
    assert_eq!(
        challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    assert_eq!(base64url(b"\xfb\xff"), "-_8");
}

#[test]
fn the_address_carries_port_state_challenge_and_the_name_of_this_machine() {
    let world = World::new();
    let app = world.app();
    let start = app.cloud_browser_start("muster.wirdrei.cloud").unwrap();
    assert_eq!(start.origin, HUB);
    assert_eq!(start.manual_url, None, "the browser opened");
    let url = opened(&world);
    assert_eq!(url.origin().ascii_serialization(), HUB);
    assert_eq!(url.path(), "/connect/device");
    assert_eq!(param(&url, "port"), start.port.to_string());
    assert!(start.port >= 1024);
    let state = param(&url, "state");
    assert_eq!(state.len(), 43);
    assert!(state.bytes().all(|b| (0x21..=0x7e).contains(&b)));
    let challenge = param(&url, "code_challenge");
    assert_eq!(challenge.len(), 43);
    assert!(challenge
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    assert_eq!(param(&url, "code_challenge_method"), "S256");
    assert_eq!(param(&url, "name"), "annas-macbook");
    // What the person reads in the window holds neither state nor challenge.
    let shown = serde_json::to_string(&start).unwrap();
    assert!(
        !shown.contains(&state) && !shown.contains(&challenge),
        "{shown}"
    );
    app.cancel_cloud_browser();
}

#[test]
fn verifier_and_state_differ_between_two_attempts() {
    let world = World::new();
    let app = world.app();
    app.cloud_browser_start(HUB).unwrap();
    let first = opened(&world);
    app.cancel_cloud_browser();
    app.cloud_browser_start(HUB).unwrap();
    let second = opened(&world);
    app.cancel_cloud_browser();
    assert_ne!(param(&first, "state"), param(&second, "state"));
    assert_ne!(
        param(&first, "code_challenge"),
        param(&second, "code_challenge")
    );
}

#[test]
fn the_listener_binds_127_0_0_1_only() {
    let listener = bind().unwrap();
    let address = listener.local_addr().unwrap();
    assert_eq!(address.ip(), std::net::Ipv4Addr::LOCALHOST);
    assert!(address.port() >= 1024);
    // The address of this machine in its network, found without sending
    // anything (a UDP connect only picks the route). There the port is shut.
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    if probe.connect("192.0.2.1:9").is_ok() {
        let own = probe.local_addr().unwrap().ip();
        if !own.is_loopback() && !own.is_unspecified() {
            let outside = std::net::SocketAddr::new(own, address.port());
            assert!(
                TcpStream::connect_timeout(&outside, Duration::from_millis(500)).is_err(),
                "reachable at {outside}"
            );
        }
    }
}

#[test]
fn wrong_state_other_path_or_missing_code_is_refused_and_the_wait_goes_on() {
    let world = World::new();
    world
        .http
        .post(&redeem_url(), reply(200, tokens(ACCESS, REFRESH)));
    world.http.get(&format!("{HUB}/api/me"), reply(200, ME));
    let app = std::sync::Arc::new(world.app());
    let start = app.cloud_browser_start(HUB).unwrap();
    let url = opened(&world);
    let state = param(&url, "state");
    let waiting = wait_in_thread(app.clone());

    let wrong = hit(start.port, &callback(CODE, "not-the-state")).unwrap();
    assert!(wrong.starts_with("HTTP/1.1 400"), "{wrong}");
    let other = hit(start.port, "/favicon.ico").unwrap();
    assert!(other.starts_with("HTTP/1.1 404"), "{other}");
    let no_code = hit(start.port, &format!("/callback?state={state}")).unwrap();
    assert!(no_code.starts_with("HTTP/1.1 400"), "{no_code}");
    let twice = hit(
        start.port,
        &format!("/callback?code={CODE}&state={state}&state={state}"),
    )
    .unwrap();
    assert!(twice.starts_with("HTTP/1.1 400"), "{twice}");
    let post = hit_with(start.port, "POST", &callback(CODE, &state)).unwrap();
    assert!(post.starts_with("HTTP/1.1 405"), "{post}");
    for answer in [&wrong, &other, &no_code, &twice, &post] {
        assert!(
            !answer.contains(CODE) && !answer.contains(&state),
            "{answer}"
        );
        assert!(answer.contains("Referrer-Policy: no-referrer"), "{answer}");
    }
    assert_eq!(world.http.count(&redeem_url()), 0, "nothing redeemed yet");

    let good = hit(start.port, &callback(CODE, &state)).unwrap();
    let status = waiting.join().unwrap().unwrap();

    // The browser goes back to the page of the cloud, without the code.
    assert!(good.starts_with("HTTP/1.1 303"), "{good}");
    assert!(
        good.contains(&format!("Location: {HUB}/connect/device\r\n")),
        "{good}"
    );
    for header in [
        "Referrer-Policy: no-referrer",
        "Cache-Control: no-store",
        "Content-Security-Policy: default-src 'none'",
    ] {
        assert!(good.contains(header), "{header} in {good}");
    }
    let body = good.split("\r\n\r\n").nth(1).unwrap();
    assert!(
        body.contains("Du kannst dieses Fenster schliessen."),
        "{body}"
    );
    assert!(
        !body.contains("<script") && !body.contains("http"),
        "{body}"
    );
    assert!(!good.contains(CODE) && !good.contains(&state), "{good}");

    // Redeemed once, as JSON, with the verifier of the challenge.
    let sent: Vec<_> = world
        .http
        .sent()
        .into_iter()
        .filter(|s| s.url == redeem_url())
        .collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, Method::Post);
    assert!(sent[0]
        .headers
        .iter()
        .any(|(k, v)| k == "content-type" && v == "application/json"));
    let body: serde_json::Value = serde_json::from_str(sent[0].body.as_deref().unwrap()).unwrap();
    assert_eq!(body["code"], CODE);
    let verifier = body["code_verifier"].as_str().unwrap();
    assert_eq!(verifier.len(), 43);
    assert_eq!(challenge(verifier), param(&url, "code_challenge"));

    // The refresh token only in the keychain; the address in the config.
    let stored = world.secrets.value(SERVICE, ACCOUNT).unwrap();
    assert!(stored.contains(REFRESH) && stored.contains(HUB));
    let config = std::fs::read_to_string(world.env.home.join("config/w3d/config.json")).unwrap();
    assert!(config.contains(HUB) && !config.contains(REFRESH));

    match &status {
        CloudStatus::Connected {
            origin,
            credential,
            person,
            device,
        } => {
            assert_eq!(origin, HUB);
            assert_eq!(*credential, Some(Credential::App));
            assert_eq!(person.as_ref().unwrap().name, "Anna Muster");
            assert_eq!(device.as_ref().unwrap().name, "annas-macbook");
        }
        other => panic!("{other:?}"),
    }
    let json = serde_json::to_string(&status).unwrap();
    for secret in [CODE, ACCESS, REFRESH, verifier, &state] {
        assert!(!json.contains(secret), "{json}");
    }

    // The listener is gone: a second callback finds nobody.
    assert!(hit(start.port, &callback(CODE, &state)).is_err());
    assert!(port_is_free(start.port));
}

#[test]
fn no_callback_runs_out_of_time_and_frees_the_port() {
    let world = World::new();
    let app = world
        .app()
        .with_callback_timeout(Duration::from_millis(300));
    let start = app.cloud_browser_start(HUB).unwrap();
    let state = param(&opened(&world), "state");
    let error = app.cloud_browser_wait().unwrap_err().to_string();
    assert!(error.contains("Zeit"), "{error}");
    assert!(!error.contains(&state), "{error}");
    assert!(port_is_free(start.port));
    assert!(world.secrets.value(SERVICE, ACCOUNT).is_none());
    // The next attempt may start.
    app.cloud_browser_start(HUB).unwrap();
    app.cancel_cloud_browser();
}

#[test]
fn cancel_frees_the_port_at_once() {
    let world = World::new();
    let app = std::sync::Arc::new(world.app());
    let start = app.cloud_browser_start(HUB).unwrap();
    let waiting = wait_in_thread(app.clone());
    std::thread::sleep(Duration::from_millis(100));
    app.cancel_cloud_browser();
    let error = waiting.join().unwrap().unwrap_err().to_string();
    assert!(error.contains("abgebrochen"), "{error}");
    assert!(port_is_free(start.port));

    // Cancelled before anyone waits: the port is free too.
    let start = app.cloud_browser_start(HUB).unwrap();
    app.cancel_cloud_browser();
    assert!(port_is_free(start.port));
    assert!(app.cloud_browser_wait().is_err(), "nothing waits any more");
}

#[test]
fn a_refused_redeem_is_a_clear_sentence_and_stores_nothing() {
    let world = World::new();
    world
        .http
        .post(&redeem_url(), reply(401, r#"{"error":"refused"}"#));
    let app = std::sync::Arc::new(world.app());
    let start = app.cloud_browser_start(HUB).unwrap();
    let state = param(&opened(&world), "state");
    let waiting = wait_in_thread(app.clone());
    let page = hit(start.port, &callback(CODE, &state)).unwrap();
    let error = waiting.join().unwrap().unwrap_err().to_string();
    assert!(error.contains("abgelehnt"), "{error}");
    let verifier =
        serde_json::from_str::<serde_json::Value>(world.http.sent()[0].body.as_deref().unwrap())
            .unwrap()["code_verifier"]
            .as_str()
            .unwrap()
            .to_string();
    for secret in [CODE, &state, &verifier] {
        assert!(!error.contains(secret), "{error}");
        assert!(!page.contains(secret), "{page}");
    }
    // The browser reads it too, and stays on this machine.
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(!page.contains("Location:"), "{page}");
    assert!(world.secrets.value(SERVICE, ACCOUNT).is_none());
    assert_eq!(app.cloud_status().unwrap(), CloudStatus::NotConnected);
    assert!(port_is_free(start.port));
}

#[test]
fn a_cloud_out_of_reach_at_redeem_says_so_and_stores_nothing() {
    let world = World::new();
    let app = std::sync::Arc::new(world.app());
    let start = app.cloud_browser_start(HUB).unwrap();
    let state = param(&opened(&world), "state");
    let waiting = wait_in_thread(app.clone());
    hit(start.port, &callback(CODE, &state)).unwrap();
    let error = waiting.join().unwrap().unwrap_err().to_string();
    assert!(error.contains("nicht erreichbar"), "{error}");
    assert!(!error.contains(CODE) && !error.contains(&state), "{error}");
    assert!(world.secrets.value(SERVICE, ACCOUNT).is_none());
}

#[test]
fn one_sign_in_in_the_browser_at_a_time() {
    let world = World::new();
    let app = world.app();
    let first = app.cloud_browser_start(HUB).unwrap();
    let error = app.cloud_browser_start(HUB).unwrap_err().to_string();
    assert!(error.contains("schon"), "{error}");
    assert_eq!(world.browser.opened.lock().unwrap().len(), 1);
    app.cancel_cloud_browser();
    assert!(port_is_free(first.port));
}

#[test]
fn without_a_browser_the_address_is_given_to_open_by_hand() {
    let world = World::new();
    *world.browser.fail.lock().unwrap() = true;
    let app = world.app();
    let start = app.cloud_browser_start(HUB).unwrap();
    let manual = start.manual_url.clone().expect("the address to copy");
    assert_eq!(manual, world.browser.last().unwrap());
    assert!(manual.starts_with(&format!("{HUB}/connect/device?port=")));
    app.cancel_cloud_browser();
}

#[test]
fn only_https_or_this_machine_opens_in_the_browser() {
    let world = World::new();
    let app = world.app();
    assert!(app.cloud_browser_start("http://x.wirdrei.cloud").is_err());
    assert!(world.browser.opened.lock().unwrap().is_empty());
    app.cloud_browser_start("http://localhost:4000").unwrap();
    assert!(world
        .browser
        .last()
        .unwrap()
        .starts_with("http://localhost:4000/connect/device?"));
    app.cancel_cloud_browser();
}

#[test]
fn the_name_of_the_machine_is_cleaned() {
    assert_eq!(
        device_name("annas-macbook.local").as_deref(),
        Some("annas-macbook")
    );
    assert_eq!(
        device_name(" Büro\u{7}\u{202e}PC\n ").as_deref(),
        Some("BüroPC")
    );
    assert_eq!(device_name("\u{1}\u{2}"), None);
    assert_eq!(device_name(""), None);
    let long = "x".repeat(200);
    assert_eq!(device_name(&long).unwrap().chars().count(), 80);
    let wide = "ü".repeat(100);
    assert_eq!(device_name(&wide).unwrap().chars().count(), 80);
}

#[test]
fn without_a_host_name_the_hub_names_the_laptop() {
    let world = World::new();
    *world.env.host.lock().unwrap() = None;
    let app = world.app();
    app.cloud_browser_start(HUB).unwrap();
    assert!(!world.browser.last().unwrap().contains("name="));
    app.cancel_cloud_browser();
}

#[test]
fn status_names_the_person_from_api_me_and_never_a_token() {
    let world = World::new();
    let app = connected_in_browser(&world);
    // The window holds the access token: no renewal for the status.
    let refresh_url = format!("{HUB}/api/auth/refresh");
    let status = app.cloud_status().unwrap();
    assert_eq!(world.http.count(&refresh_url), 0);
    let me = world
        .http
        .sent()
        .into_iter()
        .rfind(|s| s.url == format!("{HUB}/api/me"))
        .unwrap();
    assert!(me
        .headers
        .iter()
        .any(|(k, v)| k == "authorization" && v == &format!("Bearer {ACCESS}")));
    assert!(
        matches!(&status, CloudStatus::Connected { person: Some(p), .. } if p.email == "anna@muster.ch")
    );

    // A new start of w3d renews first, then asks who.
    world.http.post(
        &refresh_url,
        reply(200, tokens("access-BBB", "refresh-BBB")),
    );
    let fresh = world.app();
    let status = fresh.cloud_status().unwrap();
    assert_eq!(world.http.count(&refresh_url), 1);
    let json = serde_json::to_string(&status).unwrap();
    assert!(
        json.contains("Anna Muster") && json.contains("annas-macbook"),
        "{json}"
    );
    for secret in [ACCESS, REFRESH, "access-BBB", "refresh-BBB", CODE] {
        assert!(!json.contains(secret), "{json}");
    }
    assert!(world
        .secrets
        .value(SERVICE, ACCOUNT)
        .unwrap()
        .contains("refresh-BBB"));
}

#[test]
fn an_access_token_turned_away_is_renewed_once() {
    let world = World::new();
    let app = connected_in_browser(&world);
    let me_url = format!("{HUB}/api/me");
    world
        .http
        .on(Method::Get, &me_url, vec![reply(401, ""), reply(200, ME)]);
    world.http.post(
        &format!("{HUB}/api/auth/refresh"),
        reply(200, tokens("access-BBB", "refresh-BBB")),
    );
    assert!(matches!(
        app.cloud_status().unwrap(),
        CloudStatus::Connected {
            person: Some(_),
            ..
        }
    ));
    let last = world
        .http
        .sent()
        .into_iter()
        .rfind(|s| s.url == me_url)
        .unwrap();
    assert!(last
        .headers
        .iter()
        .any(|(k, v)| k == "authorization" && v == "Bearer access-BBB"));
}

#[test]
fn a_revoked_device_is_no_longer_connected_and_its_token_goes() {
    let world = World::new();
    connected_in_browser(&world);
    world.http.post(
        &format!("{HUB}/api/auth/refresh"),
        reply(401, r#"{"error":"revoked"}"#),
    );
    let app = world.app();
    match app.cloud_status().unwrap() {
        CloudStatus::Revoked { origin, reason } => {
            assert_eq!(origin, HUB);
            assert!(reason.contains("nicht mehr verbunden"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    assert!(world.secrets.value(SERVICE, ACCOUNT).is_none());
    assert_eq!(app.cloud_status().unwrap(), CloudStatus::NotConnected);
}

#[test]
fn the_list_of_icms_comes_with_the_app_token() {
    let world = World::new();
    let app = connected_in_browser(&world);
    let icms = format!("{HUB}/api/icms");
    world.http.get(
        &icms,
        reply(
            200,
            r#"{"data":[{"id":"i1","type":"icm","attributes":{"name":"Muster Bau","remote_url":"https://git.muster.ch/m/plan.git"}}]}"#,
        ),
    );
    let list = app.cloud_icms().unwrap();
    assert_eq!(list.icms.len(), 1);
    assert!(list.hints.is_empty());
    let sent = world
        .http
        .sent()
        .into_iter()
        .rfind(|s| s.url == icms)
        .unwrap();
    assert!(sent
        .headers
        .iter()
        .any(|(k, v)| k == "authorization" && v == &format!("Bearer {ACCESS}")));
}

#[test]
fn disconnect_signs_out_and_without_the_cloud_still_forgets_here() {
    let world = World::new();
    let app = connected_in_browser(&world);
    let sign_out = format!("{HUB}/api/auth/sign_out");
    world.http.post(&sign_out, reply(204, ""));
    let done = app.cloud_disconnect().unwrap();
    assert!(done.signed_out && done.note.is_none());
    let sent = world
        .http
        .sent()
        .into_iter()
        .rfind(|s| s.url == sign_out)
        .unwrap();
    assert!(sent.body.unwrap().contains(REFRESH));
    assert!(world.secrets.value(SERVICE, ACCOUNT).is_none());
    assert_eq!(app.cloud_status().unwrap(), CloudStatus::NotConnected);

    let world = World::new();
    let app = connected_in_browser(&world);
    let done = app.cloud_disconnect().unwrap();
    assert!(!done.signed_out);
    let note = done.note.unwrap();
    assert!(note.contains("nicht erreichbar"), "{note}");
    assert!(!note.contains(REFRESH));
    assert!(world.secrets.value(SERVICE, ACCOUNT).is_none());
    assert_eq!(app.cloud_status().unwrap(), CloudStatus::NotConnected);
}
