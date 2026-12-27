//! Fakes of the ports for the tests: a temporary home, scripted HTTP, a
//! recording runner over `fixtures/fakecli`, an in-memory keychain.
#![allow(dead_code)]
#[cfg(unix)]
pub mod cloud;
#[cfg(unix)]
pub mod git;
#[cfg(unix)]
pub mod tls;

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use w3d_core::ports::{
    Browser, Command, Env, Http, HttpRequest, HttpResponse, Method, Os, Output, Runner, Secret,
    Secrets,
};
use w3d_core::real::ProcessRunner;
use w3d_core::App;

pub const FAKECLI: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fakecli");

#[derive(Clone)]
pub struct FakeEnv {
    pub home: PathBuf,
    pub os: Os,
    pub arch: String,
    pub path: Arc<Mutex<Vec<PathBuf>>>,
    pub now: Arc<AtomicU64>,
    pub user_path: Arc<Mutex<Vec<String>>>,
    pub host: Arc<Mutex<Option<String>>>,
    /// The variables of the environment this fake process sees.
    pub vars: Arc<Mutex<HashMap<String, String>>>,
    /// The folders that exist outside the temporary home (`/var/wb`).
    pub dirs: Arc<Mutex<Vec<PathBuf>>>,
    pub cwd: Arc<Mutex<Option<PathBuf>>>,
}

impl FakeEnv {
    pub fn new(home: &Path) -> Self {
        FakeEnv {
            home: home.to_path_buf(),
            os: Os::Mac,
            arch: "arm64".into(),
            path: Arc::new(Mutex::new(Vec::new())),
            now: Arc::new(AtomicU64::new(1_800_000_000)),
            user_path: Arc::new(Mutex::new(Vec::new())),
            host: Arc::new(Mutex::new(Some("annas-macbook.local".into()))),
            vars: Arc::default(),
            dirs: Arc::default(),
            cwd: Arc::default(),
        }
    }

    pub fn set_var(&self, name: &str, value: &str) {
        self.vars
            .lock()
            .unwrap()
            .insert(name.to_string(), value.to_string());
    }

    pub fn unset_var(&self, name: &str) {
        self.vars.lock().unwrap().remove(name);
    }

    pub fn advance(&self, seconds: u64) {
        self.now.fetch_add(seconds, Ordering::SeqCst);
    }

    pub fn bin_dir(&self) -> PathBuf {
        self.home.join(".icm").join("bin")
    }
}

impl Env for FakeEnv {
    fn home(&self) -> PathBuf {
        self.home.clone()
    }
    fn config_dir(&self) -> PathBuf {
        self.home.join("config")
    }
    fn os(&self) -> Os {
        self.os
    }
    fn arch(&self) -> String {
        self.arch.clone()
    }
    fn path(&self) -> Vec<PathBuf> {
        self.path.lock().unwrap().clone()
    }
    fn now(&self) -> u64 {
        self.now.load(Ordering::SeqCst)
    }
    fn shell_profile(&self) -> Option<PathBuf> {
        Some(self.home.join(".zprofile"))
    }
    fn user_path(&self) -> Result<Vec<String>, String> {
        Ok(self.user_path.lock().unwrap().clone())
    }
    fn set_user_path(&self, entries: &[String]) -> Result<(), String> {
        *self.user_path.lock().unwrap() = entries.to_vec();
        Ok(())
    }
    fn host_name(&self) -> Option<String> {
        self.host.lock().unwrap().clone()
    }
    fn var(&self, name: &str) -> Option<String> {
        self.vars.lock().unwrap().get(name).cloned()
    }
    fn dir_exists(&self, path: &Path) -> bool {
        self.dirs.lock().unwrap().iter().any(|d| d == path)
    }
    fn current_dir(&self) -> Option<PathBuf> {
        self.cwd.lock().unwrap().clone()
    }
}

/// Records each address it is asked to open and opens nothing. With `fail`
/// set, it answers like a system without a browser.
#[derive(Clone, Default)]
pub struct FakeBrowser {
    pub opened: Arc<Mutex<Vec<String>>>,
    pub fail: Arc<Mutex<bool>>,
}

impl FakeBrowser {
    pub fn last(&self) -> Option<String> {
        self.opened.lock().unwrap().last().cloned()
    }
}

impl Browser for FakeBrowser {
    fn open(&self, url: &str) -> Result<(), String> {
        self.opened.lock().unwrap().push(url.to_string());
        if *self.fail.lock().unwrap() {
            return Err("kein Browser".into());
        }
        Ok(())
    }
}

#[derive(Clone)]
pub enum Reply {
    Ok {
        status: u16,
        location: Option<String>,
        body: Vec<u8>,
    },
    /// The body breaks after this many bytes.
    Broken {
        status: u16,
        body: Vec<u8>,
        after: usize,
    },
    /// No answer at all.
    Offline,
}

pub fn reply(status: u16, body: impl Into<Vec<u8>>) -> Reply {
    Reply::Ok {
        status,
        location: None,
        body: body.into(),
    }
}

pub fn redirect(location: &str) -> Reply {
    Reply::Ok {
        status: 302,
        location: Some(location.into()),
        body: Vec::new(),
    }
}

#[derive(Clone, Debug)]
pub struct Sent {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub timeout: Option<std::time::Duration>,
}

type Routes = HashMap<(String, String), Vec<Reply>>;

/// Answers by method and URL; each route may hold a queue of replies (the last
/// one repeats). Anything unknown is offline.
#[derive(Clone, Default)]
pub struct FakeHttp {
    routes: Arc<Mutex<Routes>>,
    pub sent: Arc<Mutex<Vec<Sent>>>,
}

fn method_name(m: Method) -> String {
    match m {
        Method::Get => "GET".into(),
        Method::Post => "POST".into(),
    }
}

impl FakeHttp {
    pub fn on(&self, method: Method, url: &str, replies: Vec<Reply>) {
        self.routes
            .lock()
            .unwrap()
            .insert((method_name(method), url.to_string()), replies);
    }

    pub fn get(&self, url: &str, reply: Reply) {
        self.on(Method::Get, url, vec![reply]);
    }

    pub fn post(&self, url: &str, reply: Reply) {
        self.on(Method::Post, url, vec![reply]);
    }

    pub fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }

    pub fn count(&self, url: &str) -> usize {
        self.sent().iter().filter(|s| s.url == url).count()
    }
}

struct BrokenReader {
    data: Vec<u8>,
    pos: usize,
    after: usize,
}

impl Read for BrokenReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.after {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "connection reset",
            ));
        }
        let end = (self.pos + buf.len()).min(self.after).min(self.data.len());
        let n = end - self.pos;
        buf[..n].copy_from_slice(&self.data[self.pos..end]);
        self.pos = end;
        Ok(n)
    }
}

impl Http for FakeHttp {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        self.sent.lock().unwrap().push(Sent {
            method: request.method,
            url: request.url.clone(),
            headers: request.headers.clone(),
            body: request
                .body
                .as_ref()
                .map(|b| String::from_utf8_lossy(b).into_owned()),
            timeout: request.timeout,
        });
        let mut routes = self.routes.lock().unwrap();
        let key = (method_name(request.method), request.url.clone());
        let reply = match routes.get_mut(&key) {
            Some(queue) if queue.len() > 1 => queue.remove(0),
            Some(queue) if queue.len() == 1 => queue[0].clone(),
            _ => Reply::Offline,
        };
        match reply {
            Reply::Ok {
                status,
                location,
                body,
            } => Ok(HttpResponse {
                status,
                location,
                body: Box::new(std::io::Cursor::new(body)),
            }),
            Reply::Broken {
                status,
                body,
                after,
            } => Ok(HttpResponse {
                status,
                location: None,
                body: Box::new(BrokenReader {
                    data: body,
                    pos: 0,
                    after,
                }),
            }),
            Reply::Offline => Err("no network".into()),
        }
    }
}

/// The real process runner, recording each command.
#[derive(Clone, Default)]
pub struct RecordingRunner {
    pub commands: Arc<Mutex<Vec<Command>>>,
}

impl RecordingRunner {
    pub fn commands(&self) -> Vec<Command> {
        self.commands.lock().unwrap().clone()
    }
}

impl Runner for RecordingRunner {
    fn run(&self, command: &Command) -> Result<Output, String> {
        self.commands.lock().unwrap().push(command.clone());
        run_stand_in(command)
    }
}

/// Runs `fakecli`. It is a shell script, which Windows does not start by
/// itself: there the `sh` that git brings along runs it.
pub fn run_stand_in(command: &Command) -> Result<Output, String> {
    if !cfg!(windows) {
        return ProcessRunner.run(command);
    }
    let mut by_sh = command.clone();
    by_sh.program = "sh".into();
    by_sh
        .args
        .insert(0, command.program.to_string_lossy().into_owned());
    ProcessRunner.run(&by_sh)
}

/// Records each command and starts nothing; every command gets `answer`.
#[derive(Clone)]
pub struct RecordOnlyRunner {
    pub commands: Arc<Mutex<Vec<Command>>>,
    pub answer: Output,
}

impl RecordOnlyRunner {
    pub fn new(stdout: &str) -> Self {
        RecordOnlyRunner {
            commands: Arc::default(),
            answer: Output {
                code: Some(0),
                stdout: format!("{stdout}\n"),
                stderr: String::new(),
            },
        }
    }

    pub fn commands(&self) -> Vec<Command> {
        self.commands.lock().unwrap().clone()
    }
}

impl Runner for RecordOnlyRunner {
    fn run(&self, command: &Command) -> Result<Output, String> {
        self.commands.lock().unwrap().push(command.clone());
        Ok(self.answer.clone())
    }
}

type Answer = Arc<dyn Fn(&Command) -> Result<Output, String> + Send + Sync>;

/// Records each command and answers with a function of it; starts nothing.
#[derive(Clone)]
pub struct FnRunner {
    pub commands: Arc<Mutex<Vec<Command>>>,
    pub answer: Answer,
}

impl FnRunner {
    pub fn new(
        answer: impl Fn(&Command) -> Result<Output, String> + Send + Sync + 'static,
    ) -> Self {
        FnRunner {
            commands: Arc::default(),
            answer: Arc::new(answer),
        }
    }
}

impl Runner for FnRunner {
    fn run(&self, command: &Command) -> Result<Output, String> {
        self.commands.lock().unwrap().push(command.clone());
        (self.answer)(command)
    }
}

/// What a store says that nobody can write to: its own sentence.
pub const STORE_LOCKED: &str = "Der Speicher der Tests ist verschlossen.";

type Store = HashMap<(String, String), String>;

#[derive(Clone, Default)]
pub struct FakeSecrets {
    pub store: Arc<Mutex<Store>>,
    /// Whether a write fails.
    pub broken: Arc<Mutex<bool>>,
    /// The sentence a read fails with.
    pub unreadable: Arc<Mutex<Option<String>>>,
    /// The sentence a delete fails with.
    pub undeletable: Arc<Mutex<Option<String>>>,
    /// How often the keychain was asked at all (get, set, delete).
    pub asked: Arc<AtomicU64>,
}

impl FakeSecrets {
    pub fn value(&self, service: &str, account: &str) -> Option<String> {
        self.store
            .lock()
            .unwrap()
            .get(&(service.to_string(), account.to_string()))
            .cloned()
    }
}

impl Secrets for FakeSecrets {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if let Some(sentence) = self.unreadable.lock().unwrap().clone() {
            return Err(sentence);
        }
        Ok(self.value(service, account).map(Secret::new))
    }
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if *self.broken.lock().unwrap() {
            return Err(STORE_LOCKED.into());
        }
        self.store
            .lock()
            .unwrap()
            .insert((service.into(), account.into()), value.expose().into());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if let Some(sentence) = self.undeletable.lock().unwrap().clone() {
            return Err(sentence);
        }
        self.store
            .lock()
            .unwrap()
            .remove(&(service.to_string(), account.to_string()));
        Ok(())
    }
}

/// The tokens of one laptop at the Hub.
#[derive(Debug, Default)]
pub struct Rotation {
    /// The refresh token that counts now, and the one before it, which still
    /// renews once more and then kills the answer given before.
    pub current: String,
    pub previous: Option<String>,
    pub access: Vec<String>,
    pub revoked: bool,
    /// How often a renewal was asked for.
    pub asked: usize,
}

/// How an answer gets lost after the Hub renewed.
#[derive(Debug, Clone, Copy)]
pub enum Lost {
    /// No answer at all.
    Connection,
    /// The body breaks off after some bytes.
    Body,
    /// A proxy before the Hub answers this status instead.
    Proxy(u16),
}

/// A Hub whose refresh token rotates like the real one (`Hub.Auth.refresh`),
/// within the grace of the previous token. Everything but the renewal goes to
/// `rest`.
#[derive(Clone)]
pub struct RotatingHub {
    pub origin: String,
    pub state: Arc<Mutex<Rotation>>,
    pub rest: FakeHttp,
    /// How long the answer of the first renewal stays on its way.
    pub first_answer_after: std::time::Duration,
    /// How the answers of the first renewals get lost.
    pub lost: Vec<Lost>,
    /// The kind of token it hands out (`access_token`, `runner_token`).
    pub kind: &'static str,
}

impl RotatingHub {
    pub fn new(origin: &str, refresh_token: &str, rest: FakeHttp) -> Self {
        RotatingHub {
            origin: origin.into(),
            state: Arc::new(Mutex::new(Rotation {
                current: refresh_token.into(),
                ..Rotation::default()
            })),
            rest,
            first_answer_after: std::time::Duration::ZERO,
            lost: Vec::new(),
            kind: "access_token",
        }
    }

    pub fn asked(&self) -> usize {
        self.state.lock().unwrap().asked
    }

    pub fn current(&self) -> String {
        self.state.lock().unwrap().current.clone()
    }

    fn renew(&self, token: &str) -> (u16, String, usize) {
        let mut state = self.state.lock().unwrap();
        state.asked += 1;
        let n = state.asked;
        if state.revoked {
            return (401, r#"{"error":"revoked"}"#.into(), n);
        }
        if token != state.current && Some(token) != state.previous.as_deref() {
            return (401, r#"{"error":"refused"}"#.into(), n);
        }
        state.previous = Some(token.to_string());
        state.current = format!("refresh-{n}");
        let access = format!("access-{n}");
        state.access.push(access.clone());
        let body = format!(
            r#"{{"{}":"{access}","refresh_token":"{}"}}"#,
            self.kind, state.current
        );
        (200, body, n)
    }
}

impl Http for RotatingHub {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        if request.url != format!("{}/api/auth/refresh", self.origin) {
            return self.rest.send(request);
        }
        let body: serde_json::Value =
            serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
        let (mut status, body, n) = self.renew(body["refresh_token"].as_str().unwrap());
        if n == 1 {
            std::thread::sleep(self.first_answer_after);
        }
        let body: Box<dyn Read + Send> = match self.lost.get(n - 1) {
            Some(Lost::Connection) => return Err("connection reset".into()),
            Some(Lost::Body) => Box::new(BrokenReader {
                data: body.into_bytes(),
                pos: 0,
                after: 20,
            }),
            Some(Lost::Proxy(instead)) => {
                status = *instead;
                Box::new(std::io::Cursor::new(b"<html>Bad Gateway</html>".to_vec()))
            }
            None => Box::new(std::io::Cursor::new(body.into_bytes())),
        };
        Ok(HttpResponse {
            status,
            location: None,
            body,
        })
    }
}

pub struct World {
    pub dir: tempfile::TempDir,
    pub env: FakeEnv,
    pub http: FakeHttp,
    pub runner: RecordingRunner,
    pub secrets: FakeSecrets,
    pub browser: FakeBrowser,
}

impl World {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        World {
            env: FakeEnv::new(&home),
            dir,
            http: FakeHttp::default(),
            runner: RecordingRunner::default(),
            secrets: FakeSecrets::default(),
            browser: FakeBrowser::default(),
        }
    }

    pub fn app(&self) -> App {
        App::new(
            Box::new(self.env.clone()),
            Box::new(self.http.clone()),
            Box::new(self.runner.clone()),
            Box::new(self.secrets.clone()),
        )
        .with_browser(Box::new(self.browser.clone()))
    }

    /// The app with another runner (the rest as in `app`).
    pub fn app_with(&self, runner: impl Runner + 'static) -> App {
        App::new(
            Box::new(self.env.clone()),
            Box::new(self.http.clone()),
            Box::new(runner),
            Box::new(self.secrets.clone()),
        )
    }

    /// The app with another cloud (the rest as in `app`).
    pub fn app_at(&self, http: impl Http + 'static) -> App {
        App::new(
            Box::new(self.env.clone()),
            Box::new(http),
            Box::new(self.runner.clone()),
            Box::new(self.secrets.clone()),
        )
    }

    /// As after a sign-in: the address in the config, the token in the keychain.
    pub fn connect(&self, origin: &str, refresh_token: &str) {
        use w3d_core::cloud::{ACCOUNT, SERVICE};
        let dir = self.env.home.join("config/w3d");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("config.json"),
            format!(r#"{{"cloud":{{"origin":"{origin}"}}}}"#),
        )
        .unwrap();
        let stored = format!(r#"{{"origin":"{origin}","refresh_token":"{refresh_token}"}}"#);
        self.secrets
            .set(SERVICE, ACCOUNT, &Secret::new(stored))
            .unwrap();
        self.secrets.asked.store(0, Ordering::SeqCst);
    }

    /// The old ICM folder of the Mac.
    pub fn legacy_dir(&self) -> PathBuf {
        self.env.home.join("Library/Application Support/icm")
    }

    /// An ICM folder with this manifest, chosen as the current one.
    pub fn icm(&self, manifest: &str) -> PathBuf {
        let folder = self.dir.path().join("icm");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("icm.toml"), manifest).unwrap();
        self.app().use_icm(&folder).unwrap();
        folder
    }

    /// Puts `fakecli` at `dir/<name>` answering `version` with `version_line`.
    pub fn fakecli(&self, dir: &Path, name: &str, version_line: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        std::fs::copy(FAKECLI, &path).unwrap();
        make_executable(&path);
        std::fs::write(sidecar(&path, "version"), format!("{version_line}\n")).unwrap();
        path
    }
}

pub fn sidecar(program: &Path, name: &str) -> PathBuf {
    let mut s = program.as_os_str().to_owned();
    s.push(format!(".{name}"));
    PathBuf::from(s)
}

/// A folder opened to change its time.
#[cfg(not(windows))]
pub fn open_folder(folder: &Path) -> std::fs::File {
    std::fs::File::open(folder).unwrap()
}

/// Windows opens a folder only with FILE_FLAG_BACKUP_SEMANTICS, here with
/// FILE_WRITE_ATTRIBUTES alone.
#[cfg(windows)]
pub fn open_folder(folder: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .access_mode(0x100)
        .custom_flags(0x0200_0000)
        .open(folder)
        .unwrap()
}

pub fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// The example from section 6 of the spec.
pub const SPEC_EXAMPLE: &str = r#"
schema = 1

[icm]
name = "Muster Bau"
version = "1.2.0"

[tool.bexio]
title = "bexio"
description = "Buchhaltung: Kontakte, Rechnungen, Belege"
bin = "bexio"
version = "0.1.0"
source = { type = "github-release", repo = "wir-drei-digital/bexio-cli" }
auth = { type = "browser" }

[tool.twentycrm]
title = "Twenty CRM"
description = "Kunden und Kontakte"
bin = "twentycrm"
version = "0.1.0"
source = { type = "github-release", repo = "wir-drei-digital/twenty-crm-cli" }
auth = { type = "key", field = "API-Schlüssel", key = "api-key" }
configure = { "base-url" = "https://crm.example.ch" }

[tool.icm-pim]
title = "Mail und Kalender"
bin = "icm-pim"
source = { type = "icm" }
auth = { type = "none" }
"#;
