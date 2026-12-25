//! On Linux the sign-in outlives the command that made it: `w3d` connects by
//! code at a small cloud on 127.0.0.1, and the next calls still know it. Every
//! path lies in a temporary home.
//!
//! Only on Linux: elsewhere this program has the real keychain of the person,
//! which no test may touch. So the test is ignored there, and does nothing even
//! when someone asks for the ignored ones.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the cloud was asked: path and body.
type Asked = Arc<Mutex<Vec<(String, String)>>>;

/// A cloud that takes one connection after the other, for a minute at most.
fn cloud() -> (String, Asked) {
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
                    let _ = answer(stream, &seen);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    });
    (origin, asked)
}

fn answer(stream: TcpStream, asked: &Asked) -> std::io::Result<()> {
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
    let (status, body) = match path.as_str() {
        // The code runs out soon, so a call that never hears of it ends too.
        "/api/auth/device/start" => (
            200,
            r#"{"user_code":"ABCD-EFGH","device_code":"dev-1","expires_in":20,"interval":1}"#,
        ),
        "/api/auth/device/poll" => (
            200,
            r#"{"runner_token":"runner-0","refresh_token":"refresh-0"}"#,
        ),
        "/api/auth/refresh" => (
            200,
            r#"{"runner_token":"runner-1","refresh_token":"refresh-1"}"#,
        ),
        "/api/auth/sign_out" => (204, ""),
        _ => (404, ""),
    };
    let mut stream = stream;
    write!(
        stream,
        "HTTP/1.1 {status} Answer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn w3d(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w3d"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("PATH", home.join("empty-path"))
        .output()
        .unwrap()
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
    let (origin, asked) = cloud();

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
