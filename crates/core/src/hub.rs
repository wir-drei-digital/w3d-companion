//! The Hub as a program in a sandbox reaches it: the access file the Runner
//! writes, and one call of a tool at the pod route of the Hub.
use crate::loopback;
use crate::ports::{Env, Http, HttpRequest, Secret};
use crate::App;
use serde_json::{json, Value};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The folder of the access file when `HUB_DIR` names none.
pub const HUB_DIR_DEFAULT: &str = "/var/wb/hub";
/// This folder marks a sandbox.
pub const SANDBOX_DIR: &str = "/var/wb";
/// How long one call of a tool may take, a message with its files included.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// How long `read_message` may take: the Hub brings the files of the message
/// into the pod meanwhile and waits up to 30 s for them.
pub const READ_TIMEOUT: Duration = Duration::from_secs(60);
/// How long the question may take whether the Hub refuses the key or the run.
const REFUSAL_TIMEOUT: Duration = Duration::from_secs(15);

pub const UNREACHABLE: &str = "Der Hub ist gerade nicht erreichbar. Versuch es gleich noch einmal.";
/// The same for a message: it may lie there already, and a second try would
/// send it twice.
pub const SEND_OPEN: &str = "Der Hub hat nicht geantwortet. Ob die Nachricht ankam, ist offen. Sieh in ein paar Minuten mit w3d message list --sent nach, bevor du sie noch einmal schickst.";
pub const ODD: &str = "Der Hub antwortet nicht wie erwartet.";
pub const KEY_REFUSED: &str = "Der Hub nimmt den Schlüssel dieses Pods nicht an.";
/// A 404 `unknown_tool` without a sentence: like any answer without one.
const UNKNOWN_TOOL_UNSAID: &str = "Der Hub antwortet nicht wie erwartet (Status 404).";
pub const ON_DEVICE: &str =
    "Mail, Nachrichten, Auslöser und Apps gehen vom Laptop noch nicht über w3d.";
pub const NO_SIGN_IN: &str =
    "In einer Sandbox meldest du dich nicht an. Der Pod weist sich selbst aus.";
pub const FIXED_TOOLS: &str =
    "In einer Sandbox stehen die Werkzeuge fest. Sie kommen mit dem Image.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Environment {
    Sandbox,
    Device,
}

/// The sandbox: `HUB_DIR` is set or `/var/wb` exists. Everything else is a device.
pub fn environment(env: &dyn Env) -> Environment {
    if env.var("HUB_DIR").is_some_and(|d| !d.is_empty()) || env.dir_exists(Path::new(SANDBOX_DIR)) {
        Environment::Sandbox
    } else {
        Environment::Device
    }
}

/// The folder of `access.json` and `runs.json`.
pub fn hub_dir(env: &dyn Env) -> PathBuf {
    match env.var("HUB_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(HUB_DIR_DEFAULT),
    }
}

/// The access file with the session and the run of this call.
#[derive(Clone)]
pub struct Access {
    /// The address of the Hub without a trailing slash.
    pub url: String,
    pub key: Secret,
    /// `W3D_SESSION`, the session of the harness.
    pub session: Option<String>,
    /// The run `runs.json` names for the session.
    pub run: Option<String>,
}

impl fmt::Debug for Access {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Access")
            .field("url", &self.url)
            .field("key", &"***")
            .field("session", &self.session)
            .field("run", &self.run)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HubError {
    /// The Hub said no (exit 1).
    #[error("{0}")]
    Refused(String),
    /// No answer, or one that does not fit (exit 3).
    #[error("{0}")]
    Unreachable(String),
    /// The access file is missing or broken (exit 3).
    #[error("{0}")]
    BadAccess(String),
    /// The Hub does not know the tool (404 `unknown_tool`): exit 1 with the
    /// sentence of the Hub, exit 3 like any odd answer when it gave none.
    #[error("{}", self.message())]
    UnknownTool(Option<String>),
}

impl HubError {
    pub fn exit_code(&self) -> u8 {
        match self {
            HubError::Refused(_) | HubError::UnknownTool(Some(_)) => 1,
            HubError::Unreachable(_) | HubError::BadAccess(_) | HubError::UnknownTool(None) => 3,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            HubError::Refused(m)
            | HubError::Unreachable(m)
            | HubError::BadAccess(m)
            | HubError::UnknownTool(Some(m)) => m,
            HubError::UnknownTool(None) => UNKNOWN_TOOL_UNSAID,
        }
    }
}

/// The access file of this sandbox.
pub fn access(env: &dyn Env) -> Result<Access, HubError> {
    let dir = hub_dir(env);
    let path = dir.join("access.json");
    let data: Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .ok_or_else(|| {
            HubError::BadAccess(format!(
                "Die Zugangsdatei {} fehlt oder ist nicht lesbar. Der Hub ist von hier nicht erreichbar.",
                path.display()
            ))
        })?;
    let url = data.get("url").and_then(Value::as_str);
    let key = data.get("key").and_then(Value::as_str);
    let (url, key) = match (url, key) {
        (Some(url), Some(key))
            if (url.starts_with("http://") || url.starts_with("https://")) && !key.is_empty() =>
        {
            (url.trim_end_matches('/').to_string(), Secret::new(key))
        }
        _ => {
            return Err(HubError::BadAccess(format!(
                "In der Zugangsdatei {} fehlen Adresse oder Schlüssel, oder sie sind ungültig.",
                path.display()
            )))
        }
    };
    let session = env.var("W3D_SESSION").filter(|s| !s.is_empty());
    let run = session.as_deref().and_then(|session| {
        let text = std::fs::read_to_string(dir.join("runs.json")).ok()?;
        let runs: Value = serde_json::from_str(&text).ok()?;
        runs.get(session)
            .and_then(Value::as_str)
            .filter(|run| !run.is_empty())
            .map(str::to_string)
    });
    Ok(Access {
        url,
        key,
        session,
        run,
    })
}

/// The local commands that do not hold in a sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Local {
    /// `cloud …`
    Cloud,
    /// `install`, `update`, `login`, `logout`
    Tools,
}

/// The sentence a local command answers in a sandbox; `None` on a device.
pub fn refuse_local(env: &dyn Env, local: Local) -> Option<&'static str> {
    if environment(env) == Environment::Device {
        return None;
    }
    Some(match local {
        Local::Cloud => NO_SIGN_IN,
        Local::Tools => FIXED_TOOLS,
    })
}

/// A file that goes along with a message.
pub(crate) struct FilePart {
    /// The plain name, without a folder and without a line break.
    pub name: String,
    pub bytes: Vec<u8>,
}

impl App {
    /// One call of a tool of the Hub. In a sandbox at the pod route with the
    /// key of the pod; it never asks the keychain.
    pub fn hub_tool(
        &self,
        name: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, HubError> {
        self.hub_tool_with_files(name, args, Vec::new())
    }

    /// The same with files; only `send_message` takes any.
    pub(crate) fn hub_tool_with_files(
        &self,
        name: &str,
        args: serde_json::Value,
        files: Vec<FilePart>,
    ) -> Result<serde_json::Value, HubError> {
        match environment(self.env.as_ref()) {
            Environment::Device => Err(HubError::Refused(ON_DEVICE.into())),
            Environment::Sandbox => {
                let access = access(self.env.as_ref())?;
                let timeout = match name {
                    "read_message" => READ_TIMEOUT,
                    _ => CALL_TIMEOUT,
                };
                pod_call(self.http.as_ref(), &access, name, args, files, timeout)
            }
        }
    }
}

/// `arguments` and `files` as `multipart/form-data`: the content type and the
/// body. The names go out as they are, only `\` and `"` escaped.
fn multipart(arguments: &Value, files: Vec<FilePart>) -> Result<(String, Vec<u8>), String> {
    let boundary = loopback::random()?;
    let boundary = boundary.expose();
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"arguments\"\r\n\r\n{arguments}\r\n"
    )
    .into_bytes();
    for file in files {
        let name = file.name.replace('\\', "\\\\").replace('"', "\\\"");
        let head = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        );
        body.extend_from_slice(head.as_bytes());
        body.extend_from_slice(&file.bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    Ok((format!("multipart/form-data; boundary={boundary}"), body))
}

/// `POST {url}/pod/v1/tools/{name}` with the key of the pod: JSON, with files
/// `multipart/form-data`. No redirect is followed: the key must not go to
/// another address.
fn pod_call(
    http: &dyn Http,
    access: &Access,
    name: &str,
    args: Value,
    files: Vec<FilePart>,
    timeout: Duration,
) -> Result<Value, HubError> {
    let args = match args {
        Value::Object(map) => {
            Value::Object(map.into_iter().filter(|(_, v)| !v.is_null()).collect())
        }
        other => other,
    };
    let url = format!("{}/pod/v1/tools/{name}", access.url);
    let with_files = !files.is_empty();
    let request = if with_files {
        let (content_type, body) = multipart(&args, files).map_err(HubError::Unreachable)?;
        HttpRequest::post(url, &content_type, body)
    } else {
        HttpRequest::post_json(url, &args)
    };
    let mut request = request
        .header("authorization", format!("Bearer {}", access.key.expose()))
        .with_timeout(timeout);
    if let Some(run) = &access.run {
        request = request.header("x-w3d-run", run.clone());
    }
    // The Hub knows a run by its session too, ended or not: the session goes
    // along on every call.
    if let Some(session) = &access.session {
        request = request.header("x-w3d-session", session.clone());
    }
    http.ready().map_err(HubError::Unreachable)?;
    let unreachable = || {
        let sentence = match name {
            "send_message" => SEND_OPEN,
            _ => UNREACHABLE,
        };
        HubError::Unreachable(sentence.into())
    };
    let response = match http.send(&request) {
        Ok(response) => response,
        // The Hub refuses a wrong key or an unknown run before it reads the
        // files and may close the connection while they are still on their way.
        // ureq gives up at the first write that fails and never reads that
        // answer: ask again, without files.
        Err(_) if with_files => {
            let again = pod_call(
                http,
                access,
                "whoami",
                json!({}),
                Vec::new(),
                REFUSAL_TIMEOUT,
            );
            return Err(match again {
                Err(refused @ HubError::Refused(_)) => refused,
                _ => unreachable(),
            });
        }
        Err(_) => return Err(unreachable()),
    };
    let status = response.status;
    if (200..300).contains(&status) {
        let bytes = response.read_all().map_err(|_| unreachable())?;
        let answer: Value = serde_json::from_slice(&bytes).map_err(|_| unreachable())?;
        return match answer.get("data") {
            Some(data @ Value::Object(_)) => Ok(data.clone()),
            _ => Err(HubError::Unreachable(ODD.into())),
        };
    }
    if status == 401 {
        return Err(HubError::Refused(KEY_REFUSED.into()));
    }
    let error = response
        .read_all()
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|answer| answer.get("error").cloned());
    let field = |name: &str| {
        error
            .as_ref()
            .and_then(|e| e.get(name))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let message = field("message");
    if status == 404 && field("code").as_deref() == Some("unknown_tool") {
        return Err(HubError::UnknownTool(message));
    }
    match message {
        Some(message) if matches!(status, 400 | 404 | 422) => Err(HubError::Refused(message)),
        _ => Err(HubError::Unreachable(format!(
            "Der Hub antwortet nicht wie erwartet (Status {status})."
        ))),
    }
}
