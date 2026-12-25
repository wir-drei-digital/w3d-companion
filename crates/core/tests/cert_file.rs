//! `SSL_CERT_FILE`: its certificates count in addition to the built-in roots.
//! The real client here, against a server on this machine only.
#![cfg(unix)]
mod common;

use common::tls::Tls;
use common::*;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use w3d_core::cloud::CloudStatus;
use w3d_core::hub::HubError;
use w3d_core::ports::{Http, HttpRequest};
use w3d_core::real::UreqHttp;

/// Answers every request over TLS with «ok»; its address.
fn server(tls: Tls) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = std::io::BufReader::new(tls.accept(stream));
            let mut line = String::new();
            // A client that does not trust us breaks off here.
            while stream.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let _ = stream
                .get_mut()
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        }
    });
    format!("https://localhost:{port}/")
}

fn get(file: Option<&Path>, url: &str) -> Result<Vec<u8>, String> {
    UreqHttp::trusting(file.map(Path::to_path_buf))
        .send(&HttpRequest::get(url))?
        .read_all()
}

#[test]
fn a_server_is_trusted_with_the_file_and_refused_without_it() {
    let dir = tempfile::tempdir().unwrap();
    let tls = Tls::new(&dir.path().join("own"), "localhost");
    let other = Tls::new(&dir.path().join("other"), "localhost");
    let ca = tls.ca.clone();
    let url = server(tls);
    assert_eq!(get(Some(&ca), &url).unwrap(), b"ok");
    for file in [None, Some(other.ca.as_path())] {
        let error = get(file, &url).unwrap_err();
        assert!(error.contains("invalid peer certificate"), "{error}");
    }
}

/// Files that give no certificate, each in a folder of its own name.
fn useless(dir: &Path) -> Vec<PathBuf> {
    let file = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    };
    vec![
        dir.join("not-there.pem"),
        dir.to_path_buf(),
        file("empty.pem", ""),
        file("text.pem", "no certificate here\n"),
        file(
            "broken-off.pem",
            "-----BEGIN CERTIFICATE-----\nMIIBszCCAVmgAwIBAgIU\n",
        ),
        file(
            "nonsense.pem",
            "-----BEGIN CERTIFICATE-----\nbm9uc2Vuc2U=\n-----END CERTIFICATE-----\n",
        ),
    ]
}

#[test]
fn a_useless_file_is_a_sentence_and_no_request_goes_out() {
    let dir = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    for path in useless(dir.path()) {
        // Making the client is fine: a command without network never notices.
        let http = UreqHttp::trusting(Some(path.clone()));
        let request = HttpRequest::get(&url).with_timeout(Duration::from_secs(2));
        let error = http.send(&request).err().unwrap();
        assert!(error.contains("SSL_CERT_FILE"), "{error}");
        assert!(error.contains(&path.display().to_string()), "{error}");
        assert_eq!(http.ready().unwrap_err(), error);
    }
    assert!(listener.accept().is_err(), "nobody was asked");
}

/// The commands that swallow the reason of a failed request say this one.
#[test]
fn the_sentence_reaches_the_person() {
    const HUB: &str = "https://cloud.example.com";
    let world = World::new();
    world.connect(HUB, "refresh-0");
    let useless = || UreqHttp::trusting(Some(world.dir.path().join("not-there.pem")));
    let app = || world.app_at(useless());

    match app().cloud_status().unwrap() {
        CloudStatus::Unreachable { reason, .. } => {
            assert!(reason.contains("SSL_CERT_FILE"), "{reason}")
        }
        other => panic!("{other:?}"),
    }
    let error = app().cloud_browser_start(HUB).unwrap_err().to_string();
    assert!(error.contains("SSL_CERT_FILE"), "{error}");

    let input = "protocol=https\nhost=git.cloud.example.com\n\n";
    let answer = app().git_credential("get", None, &mut input.as_bytes());
    assert_eq!(answer.stdout.expose(), "quit=1\n");
    assert!(answer.stderr.contains("SSL_CERT_FILE"), "{}", answer.stderr);

    // In a sandbox the tools of the Hub.
    let hub_dir = world.dir.path().join("hub");
    std::fs::create_dir_all(&hub_dir).unwrap();
    std::fs::write(
        hub_dir.join("access.json"),
        r#"{"url":"https://hub.example.com","key":"made-up"}"#,
    )
    .unwrap();
    world.env.set_var("HUB_DIR", hub_dir.to_str().unwrap());
    match app().hub_tool("contacts", serde_json::json!({})) {
        Err(HubError::Unreachable(message)) => {
            assert!(message.contains("SSL_CERT_FILE"), "{message}")
        }
        other => panic!("{other:?}"),
    }
}
