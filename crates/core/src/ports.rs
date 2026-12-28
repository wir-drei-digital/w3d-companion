//! Every effect on the outside world goes through one of these traits, so the
//! tests run without network, without real CLIs and without the keychain.
use std::ffi::OsString;
use std::fmt;
use std::io::Read;
use std::path::PathBuf;

/// A secret of a CLI or of the cloud. It never prints, never serializes, and
/// leaves only through `expose`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Secret(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

#[derive(Clone)]
pub struct HttpRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// The body of a POST.
    pub body: Option<Vec<u8>>,
    /// The most this one exchange may take; `None` keeps the limits of the
    /// implementation.
    pub timeout: Option<std::time::Duration>,
}

/// Written by hand: the value of an `authorization` header shows as `***`.
impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers: Vec<(&str, &str)> = self
            .headers
            .iter()
            .map(|(name, value)| {
                if name.eq_ignore_ascii_case("authorization") {
                    (name.as_str(), "***")
                } else {
                    (name.as_str(), value.as_str())
                }
            })
            .collect();
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &headers)
            .field("body", &self.body)
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl HttpRequest {
    pub fn get(url: impl Into<String>) -> Self {
        HttpRequest {
            method: Method::Get,
            url: url.into(),
            headers: Vec::new(),
            body: None,
            timeout: None,
        }
    }

    pub fn post_json(url: impl Into<String>, body: &serde_json::Value) -> Self {
        Self::post(url, "application/json", body.to_string().into_bytes())
    }

    pub fn post(url: impl Into<String>, content_type: &str, body: Vec<u8>) -> Self {
        HttpRequest {
            method: Method::Post,
            url: url.into(),
            headers: vec![("content-type".into(), content_type.into())],
            body: Some(body),
            timeout: None,
        }
    }

    pub fn with_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

pub struct HttpResponse {
    pub status: u16,
    /// The `Location` header of a redirect.
    pub location: Option<String>,
    pub body: Box<dyn Read + Send>,
}

/// The most a body read whole may have (checksums, JSON of the cloud).
pub const MAX_BODY: u64 = 4 * 1024 * 1024;

impl HttpResponse {
    /// The whole body, at most `MAX_BODY` bytes; a longer one is refused.
    pub fn read_all(self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        self.body
            .take(MAX_BODY + 1)
            .read_to_end(&mut out)
            .map_err(|e| format!("Die Antwort brach ab: {e}"))?;
        if out.len() as u64 > MAX_BODY {
            return Err(format!(
                "Die Antwort ist grösser als {} MB und wird nicht gelesen.",
                MAX_BODY / 1024 / 1024
            ));
        }
        Ok(out)
    }
}

/// One HTTP exchange. The implementation never follows a redirect itself: the
/// core follows them and checks every host on the way. Every status comes back
/// as a response; `Err` means no answer at all (no network, broken connection).
pub trait Http: Send + Sync {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String>;

    /// Whether it can send at all; `Err` is the sentence for the person when
    /// the settings of this machine keep it from that (`SSL_CERT_FILE`). For
    /// calls that do not pass on why a request failed.
    fn ready(&self) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Command {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Goes to standard input, never into an argument.
    pub stdin: Option<Secret>,
    /// Show the output of the program to the person while it runs (a sign-in in
    /// the browser prints its address). Never set together with `stdin`.
    pub stream: bool,
    /// With `stream`: where each line goes while the program runs (the window
    /// shows the last one). Without it the lines go to standard error.
    pub on_line: Option<LineSink>,
    /// Stop the program after this long and fail. Every start has one: short
    /// for `version` and `auth status`, long for a sign-in in the browser.
    pub timeout: std::time::Duration,
    /// Set to `true` from elsewhere to stop the program early (a sign-in the
    /// person cancels).
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Variables set for this program on top of the environment of `w3d`
    /// (`GIT_TERMINAL_PROMPT=0` for a clone from the window). Never a secret.
    pub env: Vec<(String, String)>,
}

/// Takes the lines of a streamed program, one at a time, without the line
/// break and without control characters.
#[derive(Clone)]
pub struct LineSink(pub std::sync::Arc<dyn Fn(&str) + Send + Sync>);

impl LineSink {
    pub fn new(f: impl Fn(&str) + Send + Sync + 'static) -> Self {
        LineSink(std::sync::Arc::new(f))
    }

    pub fn send(&self, line: &str) {
        (self.0)(line)
    }
}

impl fmt::Debug for LineSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LineSink")
    }
}

/// `text` without control characters (escape sequences of a terminal, a
/// carriage return that would overwrite a line). Tabs become spaces.
pub fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // An escape sequence: ESC [ ... letter, or ESC and one character.
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() || c == '~' {
                        break;
                    }
                }
            } else {
                chars.next();
            }
        } else if c == '\t' {
            out.push(' ');
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Output {
    /// `None` when the program ended by a signal.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// A program that speaks to the person itself, in the folder it belongs to:
/// `bun run check` of an app, `git push`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub dir: PathBuf,
    /// Variables on top of the environment of `w3d`. Never a secret.
    pub env: Vec<(String, String)>,
}

/// How a `Script` ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    /// `None` when a signal ended it.
    pub code: Option<i32>,
    /// The signal that came for `w3d` meanwhile and was passed on: whoever
    /// started the script stops too.
    pub signal: Option<i32>,
}

/// Starts a program and waits for it. `Err` means it could not start.
pub trait Runner: Send + Sync {
    fn run(&self, command: &Command) -> Result<Output, String>;

    /// Runs a script to its end, without a time limit. All it writes goes to
    /// standard error, as it comes. What would end `w3d` meanwhile (Ctrl-C,
    /// SIGTERM, a closed terminal) ends the script.
    fn attend(&self, _script: &Script) -> Result<Ended, String> {
        Err("Dieses Programm startet keine Skripte.".into())
    }
}

/// The store of the system for the sign-in at the cloud (`real::system_secrets`):
/// the keychain, or a file on Linux. Each error is a whole sentence for the
/// person and never holds a secret.
pub trait Secrets: Send + Sync {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, String>;
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), String>;
    fn delete(&self, service: &str, account: &str) -> Result<(), String>;
    /// Where the secret lies and who can read it, as a sentence for the person
    /// after connecting. `None` where nobody has to know.
    fn place(&self) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Mac,
    Linux,
    Windows,
}

impl Os {
    /// The name in our release files.
    pub fn release_name(self) -> &'static str {
        match self {
            Os::Mac => "darwin",
            Os::Linux => "linux",
            Os::Windows => "windows",
        }
    }
}

/// Home, system, architecture, path and clock of the person. Every path the
/// core touches comes from here.
pub trait Env: Send + Sync {
    fn home(&self) -> PathBuf;
    /// The directory for settings (`~/Library/Application Support` on a Mac).
    fn config_dir(&self) -> PathBuf;
    fn os(&self) -> Os;
    /// `amd64` or `arm64`, as in our release files.
    fn arch(&self) -> String;
    /// The entries of `PATH` this process sees.
    fn path(&self) -> Vec<PathBuf>;
    /// Seconds since 1970.
    fn now(&self) -> u64;
    /// Mac and Linux: the profile of the shell where a `PATH` line goes.
    fn shell_profile(&self) -> Option<PathBuf>;
    /// Windows: the `PATH` of the user (not of the system).
    fn user_path(&self) -> Result<Vec<String>, String>;
    fn set_user_path(&self, entries: &[String]) -> Result<(), String>;
    /// Folders where a program of the system (`git`) usually lies, besides
    /// `PATH`: an app started from the Finder sees only a short `PATH`.
    fn known_program_dirs(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    /// The name of this machine in its network, raw (`annas-macbook.local`).
    /// The cloud shows it as the name of the laptop; `None` lets it choose.
    fn host_name(&self) -> Option<String> {
        None
    }
    /// A variable of the environment of this process; `None` when unset or
    /// not text.
    fn var(&self, _name: &str) -> Option<String> {
        None
    }
    /// Whether this folder exists (`/var/wb` marks a sandbox).
    fn dir_exists(&self, _path: &std::path::Path) -> bool {
        false
    }
    /// The folder the call stands in.
    fn current_dir(&self) -> Option<PathBuf> {
        None
    }
}

/// The browser of the system. Opens an address and does not wait for it.
pub trait Browser: Send + Sync {
    fn open(&self, url: &str) -> Result<(), String>;
}

/// The browser of an `App` that was given none: it opens nothing, so the
/// person gets the address to open by hand.
pub struct NoBrowser;

impl Browser for NoBrowser {
    fn open(&self, _url: &str) -> Result<(), String> {
        Err("Dieses Programm hat keinen Browser.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_past_its_limit_is_refused() {
        let response = HttpResponse {
            status: 200,
            location: None,
            body: Box::new(std::io::repeat(b'x').take(MAX_BODY + 1)),
        };
        assert!(response.read_all().is_err());
        let response = HttpResponse {
            status: 200,
            location: None,
            body: Box::new(std::io::Cursor::new(b"ok".to_vec())),
        };
        assert_eq!(response.read_all().unwrap(), b"ok");
    }

    #[test]
    fn debug_of_a_request_masks_the_authorization_header() {
        let key = "pod-key-made-up-for-the-test";
        for name in ["authorization", "Authorization", "AUTHORIZATION"] {
            let request = HttpRequest::get("http://hub.test.invalid/x")
                .header(name, format!("Bearer {key}"))
                .header("x-w3d-run", "run_1");
            let shown = format!("{request:?}");
            assert!(!shown.contains(key), "{shown}");
            assert!(shown.contains("***"), "{shown}");
            assert!(shown.contains("run_1"), "{shown}");
        }
    }

    #[test]
    fn printable_drops_escape_sequences_and_control_characters() {
        assert_eq!(
            printable("\u{1b}[1mOpen\u{1b}[0m https://x\r\u{7}\tcode"),
            "Open https://x code"
        );
    }
}
