//! The Hub as a program in a sandbox reaches it: the access file the Runner
//! writes, and one call of a tool at the pod route of the Hub.
use crate::ports::{Env, Http, HttpRequest, Secret};
use crate::App;
use serde_json::Value;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The folder of the access file when `HUB_DIR` names none.
pub const HUB_DIR_DEFAULT: &str = "/var/wb/hub";
/// This folder marks a sandbox.
pub const SANDBOX_DIR: &str = "/var/wb";
/// How long one call of a tool may take.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(120);

pub const UNREACHABLE: &str = "Der Hub ist gerade nicht erreichbar. Versuch es gleich noch einmal.";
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

impl App {
    /// One call of a tool of the Hub. In a sandbox at the pod route with the
    /// key of the pod; it never asks the keychain.
    pub fn hub_tool(
        &self,
        name: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, HubError> {
        match environment(self.env.as_ref()) {
            Environment::Device => Err(HubError::Refused(ON_DEVICE.into())),
            Environment::Sandbox => {
                let access = access(self.env.as_ref())?;
                pod_call(self.http.as_ref(), &access, name, args)
            }
        }
    }
}

/// `POST {url}/pod/v1/tools/{name}` with the key of the pod. No redirect is
/// followed: the key must not go to another address.
fn pod_call(http: &dyn Http, access: &Access, name: &str, args: Value) -> Result<Value, HubError> {
    let body = match args {
        Value::Object(map) => {
            Value::Object(map.into_iter().filter(|(_, v)| !v.is_null()).collect())
        }
        other => other,
    };
    let mut request = HttpRequest::post_json(format!("{}/pod/v1/tools/{name}", access.url), &body)
        .header("authorization", format!("Bearer {}", access.key.expose()))
        .with_timeout(CALL_TIMEOUT);
    if let Some(run) = &access.run {
        request = request.header("x-w3d-run", run.clone());
    }
    // The Hub knows a run by its session too, ended or not: the session goes
    // along on every call.
    if let Some(session) = &access.session {
        request = request.header("x-w3d-session", session.clone());
    }
    http.ready().map_err(HubError::Unreachable)?;
    let unreachable = || HubError::Unreachable(UNREACHABLE.into());
    let response = http.send(&request).map_err(|_| unreachable())?;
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
