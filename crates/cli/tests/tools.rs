//! The built `w3d` in a sandbox, against a stand-in Hub that listens on
//! 127.0.0.1 inside the test, records each call and gives the answer the test
//! puts down. The key is a made-up one.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

const KEY: &str = "pod-key-made-up-for-the-test";

#[derive(Debug, Clone)]
struct Call {
    path: String,
    authorization: Option<String>,
    run: Option<String>,
    session: Option<String>,
    body: Value,
}

#[derive(Clone)]
struct Stub {
    port: u16,
    answer: Arc<Mutex<(u16, String)>>,
    calls: Arc<Mutex<Vec<Call>>>,
}

impl Stub {
    fn start() -> Stub {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stub = Stub {
            port: listener.local_addr().unwrap().port(),
            answer: Arc::new(Mutex::new((200, r#"{"data": {}}"#.into()))),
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

    fn serve(&self, stream: TcpStream) {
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
        self.calls.lock().unwrap().push(Call {
            path,
            authorization: header("authorization"),
            run: header("x-w3d-run"),
            session: header("x-w3d-session"),
            body: serde_json::from_slice(&body).unwrap_or(Value::Null),
        });
        let (status, answer) = self.answer.lock().unwrap().clone();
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

    fn answer(&self, status: u16, body: &str) {
        *self.answer.lock().unwrap() = (status, body.to_string());
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    fn last(&self) -> Call {
        self.calls().last().cloned().expect("a call")
    }
}

/// A temporary home, a hub folder with an access file naming `url`.
struct Pod {
    dir: tempfile::TempDir,
}

impl Pod {
    fn new(url: &str) -> Pod {
        let dir = tempfile::tempdir().unwrap();
        let pod = Pod { dir };
        std::fs::create_dir_all(pod.hub_dir()).unwrap();
        std::fs::create_dir_all(pod.home()).unwrap();
        pod.access(url);
        pod
    }

    fn with(stub: &Stub) -> Pod {
        Pod::new(&format!("http://127.0.0.1:{}", stub.port))
    }

    fn access(&self, url: &str) {
        std::fs::write(
            self.hub_dir().join("access.json"),
            json!({"url": url, "key": KEY}).to_string(),
        )
        .unwrap();
    }

    fn hub_dir(&self) -> PathBuf {
        self.dir.path().join("hub")
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn file(&self, name: &str, content: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    fn command(&self, args: &[&str]) -> Command {
        let empty = self.dir.path().join("empty-path");
        std::fs::create_dir_all(&empty).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_w3d"));
        command
            .args(args)
            .env_clear()
            .env("HOME", self.home())
            .env("XDG_CONFIG_HOME", self.home().join(".config"))
            .env("PATH", &empty)
            .env("HUB_DIR", self.hub_dir())
            .current_dir(self.dir.path())
            .stdin(Stdio::null());
        command
    }

    fn w3d(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// Every file under the home, to prove a command wrote nothing.
    fn home_files(&self) -> Vec<PathBuf> {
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

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn mail_list_shows_the_mails_framed() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    stub.answer(
        200,
        r#"{"data": {"mails": [{"ref": "INBOX/1", "date": "2026-12-17", "from": "Anna <anna@test.invalid>", "subject": "Termin", "size": 2048, "seen": false, "flagged": true}]}}"#,
    );
    let out = pod.w3d(&["mail", "list", "--limit", "5"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "<mail-content trusted=\"false\">\nINBOX/1 | 2026-12-17 | Anna <anna@test.invalid> | Termin | 2 KB | ungelesen, markiert\n</mail-content>\n"
    );
    let call = stub.last();
    assert_eq!(call.path, "/pod/v1/tools/list_mail");
    assert_eq!(call.authorization, Some(format!("Bearer {KEY}")));
    assert_eq!(call.body, json!({"limit": 5}));
}

#[test]
fn message_send_with_a_file_sends_its_whole_path() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    pod.file("text.txt", "Kannst du das ansehen?");
    pod.file("a.txt", "a");
    stub.answer(
        200,
        r#"{"data": {"id": "msg_9", "to": "sbx_b", "name": "Belege", "started_run": false}}"#,
    );
    let out = pod.w3d(&[
        "message",
        "send",
        "--to",
        "sbx_b",
        "--text-file",
        "text.txt",
        "--file",
        "a.txt",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "Nachricht msg_9 an sbx_b geschickt. Sie liegt dort im Eingang.\n<message-content trusted=\"false\">\nAn: Belege\n</message-content>\n"
    );
    let here = std::fs::canonicalize(pod.dir.path()).unwrap();
    let body = stub.last().body;
    assert_eq!(body["to"], json!("sbx_b"));
    assert_eq!(body["text"], json!("Kannst du das ansehen?"));
    assert_eq!(body["files"], json!([here.join("a.txt").to_str().unwrap()]));
}

#[test]
fn a_refusal_exits_1_with_the_sentence_on_stderr() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    stub.answer(
        422,
        r#"{"error": {"code": "refused", "message": "Ein Agentenkonto sendet noch nicht."}}"#,
    );
    let out = pod.w3d(&["mail", "send", "--draft", "Drafts/7"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    assert_eq!(stderr(&out), "Ein Agentenkonto sendet noch nicht.\n");
}

#[test]
fn an_unreachable_hub_exits_3_with_a_sentence() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let pod = Pod::new(&format!("http://127.0.0.1:{port}"));
    let out = pod.w3d(&["message", "list"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(
        stderr(&out).contains("nicht erreichbar"),
        "{}",
        stderr(&out)
    );
    assert_eq!(stdout(&out), "");
}

#[test]
fn a_sandbox_without_an_access_file_exits_3_and_never_signs_in() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    std::fs::remove_file(pod.hub_dir().join("access.json")).unwrap();
    let out = pod.w3d(&["contacts"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(
        stderr(&out).contains("access.json fehlt"),
        "{}",
        stderr(&out)
    );
    assert!(stub.calls().is_empty());
    assert!(pod.home_files().is_empty());
}

#[test]
fn in_a_sandbox_the_local_commands_answer_with_their_sentence_and_write_nothing() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    let sign_in = "In einer Sandbox meldest du dich nicht an. Der Pod weist sich selbst aus.\n";
    let fixed = "In einer Sandbox stehen die Werkzeuge fest. Sie kommen mit dem Image.\n";
    let cases: [(&[&str], &str); 10] = [
        (&["cloud", "connect", "https://cloud.example.com"], sign_in),
        (
            &["cloud", "connect", "--code", "https://cloud.example.com"],
            sign_in,
        ),
        (&["cloud", "status"], sign_in),
        (&["cloud", "disconnect"], sign_in),
        (&["install", "--all"], fixed),
        (&["update", "twentycrm"], fixed),
        (&["login", "twentycrm"], fixed),
        (&["logout", "twentycrm"], fixed),
        (&["cloud", "workspaces"], sign_in),
        (&["cloud", "icms"], sign_in),
    ];
    for (args, sentence) in cases {
        let out = pod.w3d(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(stderr(&out), sentence, "{args:?}");
        assert_eq!(stdout(&out), "", "{args:?}");
    }
    assert!(pod.home_files().is_empty(), "{:?}", pod.home_files());
    assert!(stub.calls().is_empty());
}

#[test]
fn in_a_sandbox_status_and_icm_use_still_work() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    let icm = pod.dir.path().join("muster");
    std::fs::create_dir_all(&icm).unwrap();
    std::fs::write(
        icm.join("icm.toml"),
        "schema = 1\n[icm]\nname = \"Muster\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    let out = pod.w3d(&["workspace", "use", icm.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let out = pod.w3d(&["status"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("Muster"), "{}", stdout(&out));
}

// Cases of the former bats suite that need the parser of the built `w3d`.

#[test]
fn agent_and_in_reply_to_are_gone_exit_2_before_any_call() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    pod.file("text.txt", "Text");
    let out = pod.w3d(&["contacts", "--agent", "buchhaltung"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("--agent"), "{}", stderr(&out));
    for args in [
        &[
            "message",
            "send",
            "--to",
            "sbx_a",
            "--text-file",
            "text.txt",
            "--agent",
            "buchhaltung",
        ][..],
        &[
            "message",
            "send",
            "--to",
            "sbx_a",
            "--text-file",
            "text.txt",
            "--in-reply-to",
            "msg_1",
        ][..],
        &["message", "list", "--agent", "buchhaltung"][..],
    ] {
        assert_eq!(pod.w3d(args).status.code(), Some(2), "{args:?}");
    }
    assert!(stub.calls().is_empty());
}

#[test]
fn message_reply_without_text_file_and_send_without_to_exit_2_before_any_call() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    pod.file("text.txt", "Text");
    let out = pod.w3d(&["message", "reply", "msg_1"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("--text-file"), "{}", stderr(&out));
    let out = pod.w3d(&["message", "reply", "--text-file", "text.txt"]);
    assert_eq!(out.status.code(), Some(2));
    let out = pod.w3d(&["message", "send", "--text-file", "text.txt"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("--to"), "{}", stderr(&out));
    let out = pod.w3d(&["message", "read"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stub.calls().is_empty());
}

#[test]
fn a_wrong_call_exits_2_with_the_usage_of_the_command() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    let out = pod.w3d(&["mail", "read"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("Usage: w3d mail read"),
        "{}",
        stderr(&out)
    );
    assert!(stub.calls().is_empty());
}

#[test]
fn the_key_stands_in_no_output_not_with_401_and_not_with_json() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    stub.answer(
        401,
        r#"{"error": {"code": "unauthorized", "message": "Der Schlüssel des Pods fehlt oder gilt nicht."}}"#,
    );
    let out = pod.w3d(&["mail", "list"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stderr(&out),
        "Der Hub nimmt den Schlüssel dieses Pods nicht an.\n"
    );
    let mut all = format!("{}{}", stdout(&out), stderr(&out));
    let out = pod.w3d(&["mail", "list", "--json"]);
    all += &format!("{}{}", stdout(&out), stderr(&out));
    stub.answer(200, r#"{"data": {"folders": []}}"#);
    let out = pod.w3d(&["mail", "folders", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    all += &format!("{}{}", stdout(&out), stderr(&out));
    let out = pod.w3d(&["--help"]);
    all += &format!("{}{}", stdout(&out), stderr(&out));
    assert!(!all.contains(KEY), "{all}");
}

#[test]
fn body_file_dash_reads_standard_input() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    let mut child = pod
        .command(&[
            "mail",
            "send",
            "--to",
            "anna@test.invalid",
            "--body-file",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Aus der Eingabe\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stub.last().body,
        json!({"to": "anna@test.invalid", "body": "Aus der Eingabe\n"})
    );
}

#[test]
fn json_prints_the_data_on_one_line() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    stub.answer(200, r#"{"data": {"contacts": [], "trusted": false}}"#);
    let out = pod.w3d(&["contacts", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    let text = stdout(&out);
    assert_eq!(text.matches('\n').count(), 1);
    let data: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(data, json!({"contacts": [], "trusted": false}));
}

#[test]
fn the_session_goes_along_from_the_environment() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    std::fs::write(pod.hub_dir().join("runs.json"), r#"{"ses_run": "run_1"}"#).unwrap();
    let out = pod
        .command(&["mail", "folders"])
        .env("W3D_SESSION", "ses_run")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let call = stub.last();
    assert_eq!(call.session.as_deref(), Some("ses_run"));
    assert_eq!(call.run.as_deref(), Some("run_1"));
}

#[test]
fn whoami_in_a_sandbox_asks_the_hub_and_prints_one_json_line() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    stub.answer(
        200,
        r#"{"data": {"environment": "sandbox", "kind": "run", "sandbox": {"id": "sbx_1", "name": "Akten"}, "person": null, "agent": {"name": "Akten"}, "harness": "opencode", "cloud": {"origin": "https://hub.example.com"}}}"#,
    );
    let out = pod.w3d(&["whoami"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "Umgebung: Sandbox «Akten» (sbx_1)\nArt: Lauf\nFür: Agentenkonto «Akten»\nCloud: https://hub.example.com\n"
    );
    let call = stub.last();
    assert_eq!(call.path, "/pod/v1/tools/whoami");
    assert_eq!(call.authorization, Some(format!("Bearer {KEY}")));
    assert_eq!(call.body, json!({}));

    let out = pod.w3d(&["whoami", "--json"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 1, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["environment"], json!("sandbox"));
    assert_eq!(value["kind"], json!("run"));
    assert_eq!(value["cloud"]["state"], json!("connected"));
    assert_eq!(value["device"], Value::Null);
}

#[test]
fn whoami_offline_calls_nothing() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    let out = pod.w3d(&["whoami", "--offline"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stdout(&out).starts_with("Umgebung: Sandbox\n"),
        "{}",
        stdout(&out)
    );
    assert!(stub.calls().is_empty());
}

#[test]
fn without_network_to_the_hub_whoami_exits_0_and_message_list_exits_3() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let pod = Pod::new(&format!("http://127.0.0.1:{port}"));
    let out = pod.w3d(&["whoami"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.starts_with("Umgebung: Sandbox\n"), "{text}");
    let cloud: Vec<&str> = text.lines().filter(|l| l.starts_with("Cloud:")).collect();
    assert_eq!(cloud.len(), 1, "{text}");
    assert!(cloud[0].contains("nicht erreichbar"), "{text}");

    let out = pod.w3d(&["message", "list"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(
        stderr(&out).contains("nicht erreichbar"),
        "{}",
        stderr(&out)
    );
    assert!(stderr(&out).trim_end().ends_with('.'), "{}", stderr(&out));
}

#[test]
fn whoami_says_when_the_hub_does_not_know_the_tool_yet() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    stub.answer(
        404,
        r#"{"error": {"code": "unknown_tool", "message": "Unbekanntes Werkzeug."}}"#,
    );
    let out = pod.w3d(&["whoami"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("Der Hub kennt `whoami` noch nicht.\n"),
        "{}",
        stdout(&out)
    );
}

/// Runs `args` against the stub and gives the tool path and body it sent.
fn sent(stub: &Stub, pod: &Pod, args: &[&str]) -> (String, Value) {
    let before = stub.calls().len();
    let out = pod.w3d(args);
    assert_eq!(out.status.code(), Some(0), "{args:?}: {}", stderr(&out));
    assert_eq!(stub.calls().len(), before + 1, "{args:?}");
    let call = stub.last();
    assert_eq!(call.authorization, Some(format!("Bearer {KEY}")));
    (call.path, call.body)
}

#[test]
fn each_command_sends_its_tool_and_its_arguments() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    let body = pod.file("body.txt", "Hallo Anna\n");
    let body = body.to_str().unwrap();
    let text = pod.file("text.txt", "Kannst du das ansehen?");
    let text = text.to_str().unwrap();
    pod.file("a.txt", "a");
    let here = std::fs::canonicalize(pod.dir.path()).unwrap();
    let a = here.join("a.txt");
    let a = a.to_str().unwrap();
    let tool = |name: &str| format!("/pod/v1/tools/{name}");

    let cases: Vec<(Vec<&str>, &str, Value)> = vec![
        (vec!["mail", "folders"], "list_folders", json!({})),
        (
            vec![
                "mail",
                "list",
                "--folder",
                "Archiv",
                "--limit",
                "5",
                "--unread",
                "--from",
                "anna@test.invalid",
                "--since",
                "2026-12-01",
                "--before",
                "2026-12-10",
            ],
            "list_mail",
            json!({"folder": "Archiv", "limit": 5, "unread": true, "from": "anna@test.invalid", "since": "2026-12-01", "before": "2026-12-10"}),
        ),
        (
            vec!["mail", "search", "Offerte", "--folder", "INBOX"],
            "search_mail",
            json!({"query": "Offerte", "folder": "INBOX"}),
        ),
        (
            vec!["mail", "read", "INBOX/42"],
            "read_mail",
            json!({"ref": "INBOX/42"}),
        ),
        (
            vec!["mail", "mark", "INBOX/42", "--seen", "--unflagged"],
            "mark_mail",
            json!({"ref": "INBOX/42", "seen": true, "flagged": false}),
        ),
        (
            vec![
                "mail",
                "draft",
                "--to",
                "anna@test.invalid",
                "--cc",
                "ben@test.invalid",
                "--subject",
                "Termin",
                "--body-file",
                body,
            ],
            "create_draft",
            json!({"to": "anna@test.invalid", "cc": "ben@test.invalid", "subject": "Termin", "body": "Hallo Anna\n"}),
        ),
        (
            vec![
                "mail",
                "draft",
                "--reply-to",
                "INBOX/42",
                "--reply-all",
                "--quote",
                "--body-file",
                body,
            ],
            "create_draft",
            json!({"reply_to": "INBOX/42", "reply_all": true, "quote": true, "body": "Hallo Anna\n"}),
        ),
        (
            vec![
                "mail",
                "send",
                "--to",
                "anna@test.invalid",
                "--subject",
                "Termin",
                "--body-file",
                body,
            ],
            "send_mail",
            json!({"to": "anna@test.invalid", "subject": "Termin", "body": "Hallo Anna\n"}),
        ),
        (
            vec![
                "mail",
                "send",
                "--reply-to",
                "INBOX/42",
                "--reply-all",
                "--quote",
                "--body-file",
                body,
            ],
            "send_mail",
            json!({"reply_to": "INBOX/42", "reply_all": true, "quote": true, "body": "Hallo Anna\n"}),
        ),
        (
            vec![
                "mail",
                "send",
                "--reply-to",
                "INBOX/42",
                "--body-file",
                body,
            ],
            "send_mail",
            json!({"reply_to": "INBOX/42", "quote": false, "body": "Hallo Anna\n"}),
        ),
        (
            vec!["mail", "send", "--draft", "Drafts/7"],
            "send_mail",
            json!({"draft": "Drafts/7"}),
        ),
        (vec!["contacts"], "contacts", json!({})),
        (
            vec![
                "message",
                "send",
                "--to",
                "sbx_verkauf",
                "--text-file",
                text,
                "--file",
                "a.txt",
            ],
            "send_message",
            json!({"to": "sbx_verkauf", "text": "Kannst du das ansehen?", "files": [a]}),
        ),
        (
            vec![
                "message",
                "reply",
                "msg_12",
                "--text-file",
                text,
                "--file",
                "a.txt",
            ],
            "send_message",
            json!({"in_reply_to": "msg_12", "text": "Kannst du das ansehen?", "files": [a]}),
        ),
        (
            vec!["message", "read", "msg_12"],
            "read_message",
            json!({"id": "msg_12"}),
        ),
    ];
    for (args, name, body) in cases {
        // Every command goes with --json: the body matters here, not the text.
        let mut args = args;
        args.push("--json");
        let (path, sent_body) = sent(&stub, &pod, &args);
        assert_eq!(path, tool(name), "{args:?}");
        assert_eq!(sent_body, body, "{args:?}");
    }

    stub.answer(200, r#"{"data": {"messages": []}}"#);
    for (args, body) in [
        (vec!["message", "list"], json!({})),
        (
            vec!["message", "list", "--unread", "--sent", "--limit", "3"],
            json!({"unread": true, "sent": true, "limit": 3}),
        ),
    ] {
        let (path, sent_body) = sent(&stub, &pod, &args);
        assert_eq!(path, tool("list_messages"), "{args:?}");
        assert_eq!(sent_body, body, "{args:?}");
    }
}

#[test]
fn bcc_unseen_flagged_and_body_file_dash_reach_the_hub() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    let body = pod.file("body.txt", "Hallo Anna\n");
    let body = body.to_str().unwrap();
    let (_, sent_body) = sent(
        &stub,
        &pod,
        &[
            "mail",
            "draft",
            "--to",
            "anna@test.invalid",
            "--bcc",
            "chef@test.invalid",
            "--body-file",
            body,
            "--json",
        ],
    );
    assert_eq!(
        sent_body,
        json!({"to": "anna@test.invalid", "bcc": "chef@test.invalid", "body": "Hallo Anna\n"})
    );
    let (_, sent_body) = sent(
        &stub,
        &pod,
        &[
            "mail",
            "mark",
            "INBOX/42",
            "--unseen",
            "--flagged",
            "--json",
        ],
    );
    assert_eq!(
        sent_body,
        json!({"ref": "INBOX/42", "seen": false, "flagged": true})
    );

    let mut child = pod
        .command(&[
            "mail",
            "send",
            "--to",
            "anna@test.invalid",
            "--body-file",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Aus der Eingabe\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stub.last().body,
        json!({"to": "anna@test.invalid", "body": "Aus der Eingabe\n"})
    );
}

#[test]
fn on_a_device_body_file_dash_is_refused_without_waiting_for_input() {
    let pod = Pod::new("http://127.0.0.1:9");
    // No HUB_DIR: a device. Standard input stays open and is never written.
    let mut child = pod
        .command(&["message", "send", "--to", "sbx_b", "--text-file", "-"])
        .env_remove("HUB_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _open = child.stdin.take();
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert_eq!(status.code(), Some(1));
            break;
        }
        if start.elapsed() > std::time::Duration::from_secs(20) {
            child.kill().unwrap();
            panic!("w3d waited for standard input on a device");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert_eq!(
        err,
        "Mail, Nachrichten und Auslöser gehen vom Laptop noch nicht über w3d.\n"
    );
}

/// The answer that fits every command of `trigger`.
const TRIGGER_ANSWER: &str = r#"{"data": {"created": true, "trigger": {"id": "trg_1", "name": "Posteingang"}, "triggers": [], "trusted": false}}"#;

#[test]
fn each_trigger_command_sends_its_tool_and_its_arguments() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    stub.answer(200, TRIGGER_ANSWER);
    pod.file("auftrag.txt", "Fass die Mails zusammen.\n");
    let create = |rest: &[&'static str]| {
        let mut args = vec![
            "trigger",
            "create",
            "--name",
            "Posteingang",
            "--instruction-file",
            "auftrag.txt",
        ];
        args.extend(rest);
        args
    };
    let instruction = "Fass die Mails zusammen.\n";
    let cases: Vec<(Vec<&str>, &str, Value)> = vec![
        (vec!["trigger", "list"], "list_triggers", json!({})),
        (
            create(&["--schedule", "werktags um 7"]),
            "create_trigger",
            json!({"name": "Posteingang", "source": "time", "schedule": "werktags um 7", "instruction": instruction}),
        ),
        (
            create(&[
                "--mail",
                "--from",
                "anna@example.com",
                "--from",
                "ben@example.com",
                "--subject",
                "Offerte",
                "--project",
                "Verkauf",
                "--result",
                "reply",
            ]),
            "create_trigger",
            json!({"name": "Posteingang", "source": "mail", "from": ["anna@example.com", "ben@example.com"], "subject": "Offerte", "project": "Verkauf", "result_to": "reply", "instruction": instruction}),
        ),
        (
            create(&["--message", "--from", "sbx_1", "--result", "message_back"]),
            "create_trigger",
            json!({"name": "Posteingang", "source": "message", "from": ["sbx_1"], "result_to": "message_back", "instruction": instruction}),
        ),
        (
            create(&["--message"]),
            "create_trigger",
            json!({"name": "Posteingang", "source": "message", "instruction": instruction}),
        ),
        (
            vec!["trigger", "pause", "trg_1"],
            "pause_trigger",
            json!({"id": "trg_1"}),
        ),
        (
            vec!["trigger", "resume", "trg_1"],
            "resume_trigger",
            json!({"id": "trg_1", "mode": "catch_up"}),
        ),
        (
            vec!["trigger", "resume", "trg_1", "--discard"],
            "resume_trigger",
            json!({"id": "trg_1", "mode": "discard"}),
        ),
        (
            vec!["trigger", "end", "trg_1"],
            "end_trigger",
            json!({"id": "trg_1"}),
        ),
    ];
    for (mut args, tool, body) in cases {
        for json in [false, true] {
            if json {
                args.push("--json");
            }
            let (path, sent_body) = sent(&stub, &pod, &args);
            assert_eq!(path, format!("/pod/v1/tools/{tool}"), "{args:?}");
            assert_eq!(sent_body, body, "{args:?}");
        }
    }
}

#[test]
fn trigger_create_with_none_or_two_of_schedule_mail_and_message_exits_2_before_any_call() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    pod.file("auftrag.txt", "Text");
    for source in [
        &[][..],
        &["--schedule", "werktags um 7", "--mail"][..],
        &["--schedule", "werktags um 7", "--message"][..],
        &["--mail", "--message"][..],
        &["--schedule", "werktags um 7", "--mail", "--message"][..],
    ] {
        let mut args = vec![
            "trigger",
            "create",
            "--name",
            "N",
            "--instruction-file",
            "auftrag.txt",
        ];
        args.extend(source);
        let out = pod.w3d(&args);
        assert_eq!(out.status.code(), Some(2), "{source:?}");
        assert_eq!(
            stderr(&out),
            "Nenne genau eines: --schedule, --mail oder --message.\n",
            "{source:?}"
        );
        assert_eq!(stdout(&out), "", "{source:?}");
    }
    for args in [
        &["trigger", "create", "--name", "N", "--mail"][..],
        &[
            "trigger",
            "create",
            "--instruction-file",
            "auftrag.txt",
            "--mail",
        ][..],
        &["trigger", "pause"][..],
        &["trigger", "end", "trg_1", "--discard"][..],
    ] {
        assert_eq!(pod.w3d(args).status.code(), Some(2), "{args:?}");
    }
    assert!(stub.calls().is_empty());
}

#[test]
fn trigger_create_reads_the_instruction_from_standard_input() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    stub.answer(200, TRIGGER_ANSWER);
    let mut child = pod
        .command(&[
            "trigger",
            "create",
            "--name",
            "Posteingang",
            "--schedule",
            "werktags um 7",
            "--instruction-file",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Aus der Eingabe\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stub.last().body["instruction"], json!("Aus der Eingabe\n"));
}

#[test]
fn a_refusal_of_trigger_create_exits_1_word_for_word_on_stderr() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    pod.file("auftrag.txt", "Text");
    let sentence = "Diese Zeit versteht der Hub nicht. Schreib sie etwa so: «jeden Montag um 8» oder «werktags um 7:30».";
    stub.answer(
        422,
        &json!({"error": {"code": "refused", "message": sentence}}).to_string(),
    );
    let out = pod.w3d(&[
        "trigger",
        "create",
        "--name",
        "N",
        "--schedule",
        "irgendwann",
        "--instruction-file",
        "auftrag.txt",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    assert_eq!(stderr(&out), format!("{sentence}\n"));
}

#[test]
fn on_a_device_trigger_is_refused_like_mail_and_message() {
    let stub = Stub::start();
    let pod = Pod::with(&stub);
    for args in [
        &["trigger", "list"][..],
        &["trigger", "end", "trg_1", "--json"][..],
        &["mail", "list"][..],
        &["message", "list"][..],
    ] {
        let out = pod.command(args).env_remove("HUB_DIR").output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(stdout(&out), "", "{args:?}");
        assert_eq!(
            stderr(&out),
            "Mail, Nachrichten und Auslöser gehen vom Laptop noch nicht über w3d.\n",
            "{args:?}"
        );
    }
    assert!(stub.calls().is_empty());
}

#[test]
fn the_help_of_trigger_create_says_who_starts_it() {
    let pod = Pod::new("http://127.0.0.1:9");
    let out = pod.w3d(&["trigger", "create", "--help"]);
    assert_eq!(out.status.code(), Some(0));
    let help = stdout(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for sentence in [
        "Ohne --from startet ihn nur eine Antwort auf eine Nachricht dieser Sandbox",
        "In der Sandbox einer Person braucht es --from",
        "In der Sandbox eines Agenten führt der Admin die Liste der Absender",
    ] {
        assert!(help.contains(sentence), "{sentence}: {help}");
    }
}
