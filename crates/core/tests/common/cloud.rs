//! A cloud on this machine for the real git: the Hub over plain HTTP for the
//! app, and its git over HTTPS behind a proxy that takes only
//! `CONNECT git.cloud.example.com:443`. Behind it stands `git http-backend`,
//! with the answers of the real endpoint: 401 without a token that counts now,
//! 404 without access, 403 with a sentence for a push without write access.
#![allow(dead_code)]
use super::git::Git;
use super::tls::Tls;
use super::RotatingHub;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use w3d_core::ports::{Http, HttpRequest, HttpResponse, Method, Secret, Secrets};
use w3d_core::real::UreqHttp;

pub const HUB: &str = "https://cloud.example.com";
pub const GIT_HOST: &str = "git.cloud.example.com";
pub const READ_ONLY: &str = "Du hast auf diesen Workspace nur Lesezugriff.";

/// What the git of the cloud does with a request that is signed in.
#[derive(Clone, Copy, PartialEq)]
pub enum Access {
    Write,
    Read,
    None,
    /// Answers this status to everything, before it looks at the token.
    Fails(u16),
    /// Sends everyone to the same path at this server, before it looks at the
    /// token.
    Redirects(&'static str),
}

pub struct Cloud {
    pub hub: RotatingHub,
    pub access: Arc<Mutex<Access>>,
    /// Each user and token that came, and whether they counted.
    pub signed_in: Arc<Mutex<Vec<(String, String, bool)>>>,
    /// Each address a client asked the proxy for.
    pub asked_for: Arc<Mutex<Vec<String>>>,
    pub hub_port: u16,
    pub proxy_port: u16,
    pub ca: PathBuf,
}

/// The head of a request: its first line and its headers in lower case.
struct Head {
    first: Vec<String>,
    headers: Vec<(String, String)>,
}

impl Head {
    fn read(stream: &mut impl BufRead) -> Option<Head> {
        let mut line = String::new();
        stream.read_line(&mut line).ok().filter(|n| *n > 0)?;
        let first = line.split_whitespace().map(str::to_string).collect();
        let mut headers = Vec::new();
        loop {
            line.clear();
            stream.read_line(&mut line).ok().filter(|n| *n > 0)?;
            let Some((name, value)) = line.trim_end().split_once(':') else {
                return Some(Head { first, headers });
            };
            headers.push((name.to_lowercase(), value.trim().to_string()));
        }
    }

    fn get(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(n, _)| n == name);
        found.map(|(_, value)| value.as_str())
    }

    fn body(&self, stream: &mut impl BufRead) -> Vec<u8> {
        let mut body = Vec::new();
        if self.get("transfer-encoding") == Some("chunked") {
            loop {
                let mut size = String::new();
                stream.read_line(&mut size).unwrap();
                let size = u64::from_str_radix(size.trim(), 16).unwrap();
                stream.take(size).read_to_end(&mut body).unwrap();
                stream.read_line(&mut String::new()).unwrap();
                if size == 0 {
                    return body;
                }
            }
        }
        let size = self.get("content-length").map_or(0, |n| n.parse().unwrap());
        stream.take(size).read_to_end(&mut body).unwrap();
        body
    }
}

fn answer(stream: &mut impl Write, status: &str, headers: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

/// Serves each connection in a thread of its own; the port.
fn listen(serve: impl Fn(TcpStream) + Send + Sync + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let serve = Arc::new(serve);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let serve = serve.clone();
            std::thread::spawn(move || serve(stream));
        }
    });
    port
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let byte = |i: usize| u32::from(*chunk.get(i).unwrap_or(&0));
        let all = byte(0) << 16 | byte(1) << 8 | byte(2);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(all >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn unbase64(text: &str) -> String {
    let mut bits = 0u32;
    let (mut have, mut out) = (0, Vec::new());
    for c in text.bytes().filter(|c| *c != b'=') {
        let value = ALPHABET.iter().position(|a| *a == c).unwrap() as u32;
        bits = bits << 6 | value;
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
        }
    }
    String::from_utf8(out).unwrap()
}

impl Cloud {
    /// `root` holds the bare repos; the certificate goes to `dir`.
    pub fn start(hub: RotatingHub, git: &Git, root: &Path, dir: &Path) -> Cloud {
        let tls = Tls::new(dir, GIT_HOST);
        let ca = tls.ca.clone();
        let access = Arc::new(Mutex::new(Access::Write));
        let signed_in: Arc<Mutex<Vec<_>>> = Arc::default();
        let asked_for: Arc<Mutex<Vec<String>>> = Arc::default();

        let at_hub = hub.clone();
        let hub_port = listen(move |stream| {
            let mut stream = BufReader::new(stream);
            let Some(head) = Head::read(&mut stream) else {
                return;
            };
            let body = head.body(&mut stream);
            let mut request = HttpRequest::get(format!("{HUB}{}", head.first[1]));
            if head.first[0] == "POST" {
                request.method = Method::Post;
                request.body = Some(body);
            }
            request.headers = head.headers;
            match at_hub.send(&request) {
                Ok(response) => {
                    let status = response.status;
                    let body = response.read_all().unwrap();
                    answer(stream.get_mut(), &format!("{status} X"), "", &body);
                }
                Err(_) => answer(stream.get_mut(), "599 X", "", b""),
            }
        });

        let backend = Backend {
            git: git.clone(),
            root: root.to_path_buf(),
            hub: hub.clone(),
            access: access.clone(),
            signed_in: signed_in.clone(),
        };
        let asked = asked_for.clone();
        let proxy_port = listen(move |mut stream| {
            // Byte by byte: what follows the head belongs to TLS already.
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                if stream.read(&mut byte).unwrap_or(0) == 0 {
                    return;
                }
                head.push(byte[0]);
            }
            let first = String::from_utf8_lossy(&head);
            let first = first.lines().next().unwrap().to_string();
            asked.lock().unwrap().push(first.clone());
            if first != format!("CONNECT {GIT_HOST}:443 HTTP/1.1") {
                answer(&mut stream, "403 Forbidden", "", b"");
                return;
            }
            let _ = stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
            let mut stream = BufReader::new(tls.accept(stream));
            if let Some(head) = Head::read(&mut stream) {
                let body = head.body(&mut stream);
                backend.serve(&head, &body, stream.get_mut());
                stream.get_mut().conn.send_close_notify();
                let _ = stream.get_mut().flush();
            }
        });
        Cloud {
            hub,
            access,
            signed_in,
            asked_for,
            hub_port,
            proxy_port,
            ca,
        }
    }

    pub fn allow(&self, access: Access) {
        *self.access.lock().unwrap() = access;
    }

    /// Every access token the Hub ever gave out.
    pub fn tokens(&self) -> Vec<String> {
        self.hub.state.lock().unwrap().access.clone()
    }
}

struct Backend {
    git: Git,
    root: PathBuf,
    hub: RotatingHub,
    access: Arc<Mutex<Access>>,
    signed_in: Arc<Mutex<Vec<(String, String, bool)>>>,
}

impl Backend {
    fn serve(&self, head: &Head, body: &[u8], stream: &mut impl Write) {
        let access = *self.access.lock().unwrap();
        if let Access::Fails(status) = access {
            return answer(stream, &format!("{status} X"), "", b"");
        }
        if let Access::Redirects(to) = access {
            let there = format!("Location: {to}{}\r\n", head.first[1]);
            return answer(stream, "302 Found", &there, b"");
        }
        if !self.signed_in(head) {
            let realm = "WWW-Authenticate: Basic realm=\"w3d\"\r\n";
            return answer(stream, "401 Unauthorized", realm, b"");
        }
        let (path, query) = head.first[1]
            .split_once('?')
            .unwrap_or((&head.first[1], ""));
        if access == Access::None {
            return answer(stream, "404 Not Found", "", b"");
        }
        let text = "Content-Type: text/plain\r\n";
        if access == Access::Read && head.first[1].contains("git-receive-pack") {
            let said = format!("{READ_ONLY}\n");
            return answer(stream, "403 Forbidden", text, said.as_bytes());
        }
        let header = |name| head.get(name).unwrap_or("");
        let mut child = self
            .git
            .command()
            .arg("http-backend")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_PROJECT_ROOT", &self.root)
            .env("GIT_HTTP_EXPORT_ALL", "1")
            .env("REMOTE_USER", "prs_1")
            .env("PATH_INFO", path)
            .env("QUERY_STRING", query)
            .env("REQUEST_METHOD", &head.first[0])
            .env("CONTENT_TYPE", header("content-type"))
            .env("CONTENT_LENGTH", body.len().to_string())
            .env("HTTP_CONTENT_ENCODING", header("content-encoding"))
            .env("HTTP_GIT_PROTOCOL", header("git-protocol"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let body = body.to_vec();
        let feed = std::thread::spawn(move || {
            let _ = stdin.write_all(&body);
        });
        let out = child.wait_with_output().unwrap().stdout;
        feed.join().unwrap();
        let cut = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let headers = String::from_utf8(out[..cut + 2].to_vec()).unwrap();
        let status = headers
            .lines()
            .find_map(|l| l.strip_prefix("Status: "))
            .unwrap_or("200 OK")
            .to_string();
        answer(stream, &status, &headers, &out[cut + 4..]);
    }

    /// Basic with the user `w3d` and the newest access token.
    fn signed_in(&self, head: &Head) -> bool {
        let Some(basic) = head
            .get("authorization")
            .and_then(|a| a.strip_prefix("Basic "))
        else {
            return false;
        };
        let sent = unbase64(basic);
        let (user, token) = sent.split_once(':').unwrap();
        let newest = self.hub.state.lock().unwrap().access.last().cloned();
        let counts = user == "w3d" && newest.as_deref() == Some(token);
        self.signed_in
            .lock()
            .unwrap()
            .push((user.into(), token.into(), counts));
        counts
    }
}

/// The way of the app to the Hub: the same requests, to this machine.
pub struct ToHub {
    pub port: u16,
}

impl Http for ToHub {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let path = request.url.strip_prefix(HUB).ok_or("another server")?;
        let mut request = request.clone();
        request.url = format!("http://127.0.0.1:{}{path}", self.port);
        UreqHttp::default().send(&request)
    }
}

/// A keychain two processes share: one file.
#[derive(Clone)]
pub struct FileSecrets(pub PathBuf);

impl Secrets for FileSecrets {
    fn get(&self, _: &str, _: &str) -> Result<Option<Secret>, String> {
        Ok(std::fs::read_to_string(&self.0).ok().map(Secret::new))
    }
    fn set(&self, _: &str, _: &str, value: &Secret) -> Result<(), String> {
        std::fs::write(&self.0, value.expose()).map_err(|e| e.to_string())
    }
    fn delete(&self, _: &str, _: &str) -> Result<(), String> {
        let _ = std::fs::remove_file(&self.0);
        Ok(())
    }
}
