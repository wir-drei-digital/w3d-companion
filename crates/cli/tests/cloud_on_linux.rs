//! `w3d` itself, connected to a small cloud on 127.0.0.1: on Linux the sign-in
//! lies in a file, so it outlives the command that made it. Every path lies in
//! a temporary home, and git is a script of the test.
//!
//! Only on Linux: elsewhere this program has the real keychain of the person,
//! which no test may touch. So the tests are ignored there, and do nothing even
//! when someone asks for the ignored ones.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the cloud was asked: path and body.
type Asked = Arc<Mutex<Vec<(String, String)>>>;

/// A cloud that takes one connection after the other, for a minute at most,
/// and hands out tokens of this kind.
fn cloud(kind: &'static str) -> (String, Asked) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    listener.set_nonblocking(true).unwrap();
    let asked = Asked::default();
    let seen = asked.clone();
    std::thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(60);
        while Instant::now() < end {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = answer(stream, &seen, kind);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    });
    (origin, asked)
}

fn answer(stream: TcpStream, asked: &Asked, kind: &str) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let path = first.split(' ').nth(1).unwrap_or_default().to_string();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? <= 2 {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    asked
        .lock()
        .unwrap()
        .push((path.clone(), String::from_utf8_lossy(&body).into_owned()));
    let tokens = |n: usize| format!(r#"{{"{kind}":"token-{n}","refresh_token":"refresh-{n}"}}"#);
    let (status, body) = match path.as_str() {
        // The code runs out soon, so a call that never hears of it ends too.
        "/api/auth/device/start" => (
            200,
            r#"{"user_code":"ABCD-EFGH","device_code":"dev-1","expires_in":20,"interval":1}"#
                .to_string(),
        ),
        "/api/auth/device/poll" | "/api/auth/device/redeem" => (200, tokens(0)),
        "/api/auth/refresh" => (200, tokens(1)),
        "/api/auth/sign_out" => (204, String::new()),
        "/api/icms" => (
            200,
            r#"{"data":[{"id":"icm_1","type":"icm","attributes":{"name":"Muster Bau","remote_url":"https://git.example.com/muster-bau.git"}}]}"#
                .to_string(),
        ),
        _ => (404, String::new()),
    };
    let mut stream = stream;
    write!(
        stream,
        "HTTP/1.1 {status} Answer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn command(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_w3d"));
    command
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("PATH", home.join("programs"));
    command
}

fn w3d(home: &Path, args: &[&str]) -> Output {
    command(home, args).output().unwrap()
}

/// A script on the path of `w3d`.
fn program(home: &Path, name: &str, script: &str) {
    let path = home.join("programs").join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The standard output of a call that has to end well.
fn done(home: &Path, args: &[&str]) -> String {
    let out = w3d(home, args);
    let error = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{args:?}: {error}");
    String::from_utf8(out.stdout).unwrap()
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "only Linux keeps the sign-in in a file"
)]
fn the_next_call_still_knows_the_sign_in_and_disconnect_deletes_it() {
    if !cfg!(target_os = "linux") {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let folder = home.join(".config/w3d");
    let file = folder.join("sign-in.json");
    let (origin, asked) = cloud("runner_token");

    let connected = done(home, &["cloud", "connect", "--code", &origin]);
    let place = file.display().to_string();
    assert_eq!(connected.matches(&place).count(), 1, "{connected}");
    assert!(connected.contains("nur dein Benutzer"), "{connected}");
    assert!(!connected.contains("refresh-0"), "{connected}");
    assert_eq!((mode(&folder), mode(&file)), (0o700, 0o600));
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("refresh-0"));

    // Another process: it renews with the stored token and stores the new one.
    let status = done(home, &["cloud", "status"]);
    assert!(status.contains(&origin), "{status}");
    assert!(!status.contains(&place), "said once: {status}");
    assert_eq!(mode(&file), 0o600);
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("refresh-1"));

    done(home, &["cloud", "disconnect"]);
    assert!(!file.exists());
    let asked = asked.lock().unwrap().clone();
    let sent = |path: &str| {
        let bodies = asked.iter().filter(|(p, _)| p == path);
        bodies.map(|(_, body)| body.clone()).collect::<Vec<_>>()
    };
    let renewed = sent("/api/auth/refresh");
    assert!(renewed.len() == 1 && renewed[0].contains("refresh-0"));
    let ended = sent("/api/auth/sign_out");
    assert!(ended.len() == 1 && ended[0].contains("refresh-1"));
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "only Linux keeps the sign-in in a file"
)]
fn an_icm_without_a_manifest_is_fetched_with_exit_0() {
    if !cfg!(target_os = "linux") {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    // `git clone … -- <remote> <folder>`: only the folder, nothing in it.
    program(
        home,
        "git",
        "for last; do :; done\nexec /bin/mkdir -p \"$last\"",
    );
    let (origin, _) = cloud("access_token");
    done(home, &["cloud", "connect", "--code", &origin]);

    let fetch = |folder: &str, json: &[&str]| {
        let folder = home.join(folder);
        let mut args = vec!["cloud", "fetch", "Muster Bau", folder.to_str().unwrap()];
        args.extend(json);
        let out = w3d(home, &args);
        let error = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(0), "{error}");
        (String::from_utf8(out.stdout).unwrap(), error)
    };
    let sentence = "Dieser Workspace nennt keine Werkzeuge: Im Ordner liegt keine icm.toml.";
    let (stdout, stderr) = fetch("eins", &[]);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{stdout}");
    assert!(lines[0].starts_with("Geholt und gewählt: eins ("));
    assert_eq!(lines[1], sentence);
    assert_eq!(stderr, "");

    let (stdout, stderr) = fetch("zwei", &["--json"]);
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["name"], "zwei");
    assert_eq!(json.get("manifest"), Some(&serde_json::Value::Null));
    assert_eq!(stderr, format!("{sentence}\n"));
    assert!(done(home, &["status"]).starts_with("zwei  "));
}

/// The browser is a script that writes the address down; the test then calls
/// back as the browser would. Without an answer `w3d` would wait ten minutes, so
/// the test ends it after a while.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "only Linux keeps the sign-in in a file"
)]
fn after_connecting_in_the_browser_it_says_where_the_sign_in_lies() {
    if !cfg!(target_os = "linux") {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    program(
        home,
        "xdg-open",
        "printf '%s\\n' \"$1\" > \"$HOME/address\"",
    );
    let (origin, _) = cloud("access_token");
    let mut child = command(home, &["cloud", "connect", &origin])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    let mut called = false;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > end {
            child.kill().unwrap();
        }
        let address = std::fs::read_to_string(home.join("address")).unwrap_or_default();
        if !called && address.ends_with('\n') {
            called = true;
            // If this fails, the end above comes and the output says why.
            let _ = call_back(address.trim_end());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{error}");
    let said = String::from_utf8(out.stdout).unwrap();
    let file = home.join(".config/w3d/sign-in.json");
    let place = file.display().to_string();
    assert_eq!(said.matches(&place).count(), 1, "{said}");
    assert!(said.contains("Verbunden im Browser"), "{said}");
    assert!(said.contains("nur dein Benutzer"), "{said}");
    assert!(!said.contains("refresh-0"), "{said}");
    assert_eq!(mode(&file), 0o600);
}

/// What the cloud lets the browser do after the confirmation: the callback with
/// the port and the `state` of `address`.
fn call_back(address: &str) -> std::io::Result<()> {
    let value = |name: &str| {
        let query = address.split_once('?').map_or("", |(_, query)| query);
        let mut pairs = query.split('&').filter_map(|pair| pair.split_once('='));
        let found = pairs.find(|(key, _)| *key == name);
        found.map_or("", |(_, value)| value)
    };
    let mut stream = TcpStream::connect(format!("127.0.0.1:{}", value("port")))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(
        stream,
        "GET /callback?code=code-1&state={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        value("state")
    )?;
    stream.read_to_end(&mut Vec::new()).map(|_| ())
}
