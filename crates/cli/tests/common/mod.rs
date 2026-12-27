//! The stand-in Hub and the sandbox of the tests of the built `w3d`.
#![allow(dead_code)]
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

pub const KEY: &str = "pod-key-made-up-for-the-test";

#[derive(Debug, Clone)]
pub struct Call {
    pub path: String,
    pub authorization: Option<String>,
    pub run: Option<String>,
    pub session: Option<String>,
    pub body: Value,
}

/// A status and a body.
type Answer = (u16, String);

#[derive(Clone)]
pub struct Stub {
    port: u16,
    answer: Arc<Mutex<Answer>>,
    /// What single tools answer, one after the other; the last one stays.
    of_tool: Arc<Mutex<HashMap<String, Vec<Answer>>>>,
    calls: Arc<Mutex<Vec<Call>>>,
}

impl Stub {
    pub fn start() -> Stub {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stub = Stub {
            port: listener.local_addr().unwrap().port(),
            answer: Arc::new(Mutex::new((200, r#"{"data": {}}"#.into()))),
            of_tool: Arc::default(),
            calls: Arc::default(),
        };
        let shared = stub.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                shared.serve(stream);
            }
        });
        stub
    }

    pub fn serve(&self, stream: TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut first = String::new();
        if reader.read_line(&mut first).is_err() {
            return;
        }
        let path = first.split(' ').nth(1).unwrap_or("").to_string();
        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.trim_end().split_once(':') {
                headers.push((name.to_ascii_lowercase(), value.trim().to_string()));
            }
        }
        let header = |name: &str| {
            headers
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
        };
        let length: usize = header("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0; length];
        let _ = reader.read_exact(&mut body);
        let of_tool = self
            .of_tool
            .lock()
            .unwrap()
            .get_mut(path.trim_start_matches("/pod/v1/tools/"))
            .map(|answers| match answers.len() {
                1 => answers[0].clone(),
                _ => answers.remove(0),
            });
        self.calls.lock().unwrap().push(Call {
            path,
            authorization: header("authorization"),
            run: header("x-w3d-run"),
            session: header("x-w3d-session"),
            body: serde_json::from_slice(&body).unwrap_or(Value::Null),
        });
        let (status, answer) = of_tool.unwrap_or_else(|| self.answer.lock().unwrap().clone());
        let location = if (300..400).contains(&status) {
            "Location: /redirected\r\n"
        } else {
            ""
        };
        let mut stream = stream;
        let _ = write!(
            stream,
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{location}Content-Length: {}\r\nConnection: close\r\n\r\n{answer}",
            answer.len()
        );
    }

    pub fn answer(&self, status: u16, body: &str) {
        *self.answer.lock().unwrap() = (status, body.to_string());
    }

    /// What `tool` answers, one after the other; the last one stays.
    pub fn on(&self, tool: &str, answers: &[(u16, Value)]) {
        let answers = answers.iter().map(|(s, v)| (*s, v.to_string())).collect();
        self.of_tool
            .lock()
            .unwrap()
            .insert(tool.to_string(), answers);
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    pub fn last(&self) -> Call {
        self.calls().last().cloned().expect("a call")
    }
}

/// A temporary home, a hub folder with an access file naming `url`.
pub struct Pod {
    pub dir: tempfile::TempDir,
}

impl Pod {
    pub fn new(url: &str) -> Pod {
        let dir = tempfile::tempdir().unwrap();
        let pod = Pod { dir };
        std::fs::create_dir_all(pod.hub_dir()).unwrap();
        std::fs::create_dir_all(pod.home()).unwrap();
        pod.access(url);
        pod
    }

    pub fn with(stub: &Stub) -> Pod {
        Pod::new(&format!("http://127.0.0.1:{}", stub.port))
    }

    pub fn access(&self, url: &str) {
        std::fs::write(
            self.hub_dir().join("access.json"),
            json!({"url": url, "key": KEY}).to_string(),
        )
        .unwrap();
    }

    pub fn hub_dir(&self) -> PathBuf {
        self.dir.path().join("hub")
    }

    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    pub fn file(&self, name: &str, content: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let empty = self.dir.path().join("empty-path");
        std::fs::create_dir_all(&empty).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_w3d"));
        command
            .args(args)
            .env_clear()
            .env("HOME", self.home())
            .env("XDG_CONFIG_HOME", self.home().join(".config"))
            .env("USERPROFILE", self.home())
            .env("APPDATA", self.home().join(".config"))
            .envs(std::env::var_os("SystemRoot").map(|root| ("SystemRoot", root)))
            .env("PATH", &empty)
            .env("HUB_DIR", self.hub_dir())
            .current_dir(self.dir.path())
            .stdin(Stdio::null());
        command
    }

    pub fn w3d(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// Every file under the home, to prove a command wrote nothing.
    pub fn home_files(&self) -> Vec<PathBuf> {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                }
                out.push(path);
            }
        }
        let mut out = Vec::new();
        walk(&self.home(), &mut out);
        out
    }
}

pub fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}
