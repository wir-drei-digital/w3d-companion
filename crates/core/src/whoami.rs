//! `whoami`: where `w3d` runs, for whom, with which cloud and which ICM.
//!
//! The local part comes from the environment, the filesystem and the config
//! and needs no network. The cloud part comes from the Hub tool `whoami` in a
//! sandbox, and from the connection of the device on a device. A cloud that
//! cannot be reached is one line, never a failure.
use crate::cloud::{CloudStatus, Credential, Person};
use crate::hub::{self, Environment, HubError};
use crate::ports::printable;
use crate::status::Status;
use crate::{loopback, manifest, App, AuthState, InstallState};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The line when the Hub does not know the tool yet.
pub const UNKNOWN_TOOL: &str = "Der Hub kennt `whoami` noch nicht.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudState {
    Connected,
    NotConnected,
    Unreachable,
    Revoked,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cloud {
    pub origin: Option<String>,
    /// `null` when `w3d` did not ask (`--offline`).
    pub state: Option<CloudState>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Agent {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sandbox {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Device {
    /// Only when the cloud names it.
    pub id: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Icm {
    pub name: String,
    pub version: Option<String>,
    pub path: PathBuf,
}

/// The answer of `w3d whoami`. Fields that do not apply are `null`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Whoami {
    pub environment: Environment,
    /// In a sandbox from the Hub: `run`, `person`, `agent`. On a device:
    /// `app`, `runner` or `none`. `null` when nobody could say.
    pub kind: Option<String>,
    pub cloud: Cloud,
    pub person: Option<Person>,
    pub agent: Option<Agent>,
    pub sandbox: Option<Sandbox>,
    pub device: Option<Device>,
    pub icm: Option<Icm>,
    pub harness: Option<String>,
    /// Tools of the chosen ICM on a device: ready, open; `None` when it names
    /// none. Text only.
    #[serde(skip)]
    pub tools: Option<(usize, usize)>,
    /// A sentence about the cloud (why it is not reachable, what the Hub
    /// said). Text only.
    #[serde(skip)]
    pub note: Option<String>,
}

impl App {
    /// Who and where. Never fails: what is not known stays `null`. With
    /// `offline` nothing goes over the network and the stored sign-in is not read.
    pub fn whoami(&self, offline: bool) -> Whoami {
        let environment = hub::environment(self.env.as_ref());
        let mut who = Whoami {
            environment,
            kind: None,
            cloud: Cloud {
                origin: None,
                state: None,
            },
            person: None,
            agent: None,
            sandbox: None,
            device: None,
            icm: None,
            harness: None,
            tools: None,
            note: None,
        };
        match environment {
            Environment::Sandbox => self.whoami_sandbox(&mut who, offline),
            Environment::Device => self.whoami_device(&mut who, offline),
        }
        who
    }

    /// In a sandbox: the access file and the folder of the call locally, the
    /// rest from the Hub. The stored sign-in is never read.
    fn whoami_sandbox(&self, who: &mut Whoami, offline: bool) {
        who.icm = self.env.current_dir().and_then(|dir| icm_around(&dir));
        let file = hub::hub_dir(self.env.as_ref()).join("access.json");
        let access = match hub::access(self.env.as_ref()) {
            Ok(access) => access,
            Err(error) => {
                who.cloud.state = Some(if file.exists() {
                    CloudState::Unreachable
                } else {
                    CloudState::NotConnected
                });
                who.note = Some(error.message().to_string());
                return;
            }
        };
        who.cloud.origin = Some(access.url.clone());
        if offline {
            return;
        }
        match self.hub_tool("whoami", serde_json::json!({})) {
            Ok(data) => {
                who.cloud.state = Some(CloudState::Connected);
                if let Some(origin) = text_at(&data, "/cloud/origin") {
                    who.cloud.origin = Some(origin);
                }
                who.kind = text_at(&data, "/kind");
                who.harness = text_at(&data, "/harness");
                who.person = match (
                    text_at(&data, "/person/name"),
                    text_at(&data, "/person/email"),
                ) {
                    (Some(name), Some(email)) => Some(Person { name, email }),
                    _ => None,
                };
                who.agent = text_at(&data, "/agent/name").map(|name| Agent { name });
                who.sandbox = match (
                    text_at(&data, "/sandbox/id"),
                    text_at(&data, "/sandbox/name"),
                ) {
                    (Some(id), Some(name)) => Some(Sandbox { id, name }),
                    _ => None,
                };
            }
            Err(HubError::UnknownTool(_)) => {
                who.cloud.state = Some(CloudState::Connected);
                who.note = Some(UNKNOWN_TOOL.into());
            }
            Err(HubError::Refused(message)) if message == hub::KEY_REFUSED => {
                who.cloud.state = Some(CloudState::Revoked);
                who.note = Some(message);
            }
            Err(HubError::Refused(message)) => {
                who.cloud.state = Some(CloudState::Connected);
                who.note = Some(message);
            }
            Err(HubError::Unreachable(message) | HubError::BadAccess(message)) => {
                who.cloud.state = Some(CloudState::Unreachable);
                // The state already says it; another sentence only when it adds something.
                who.note = (message != hub::UNREACHABLE).then_some(message);
            }
        }
    }

    /// On a device: the chosen ICM and the name of this machine locally, the
    /// connection from the cloud that issued its token.
    fn whoami_device(&self, who: &mut Whoami, offline: bool) {
        who.device = self
            .env
            .host_name()
            .and_then(|name| loopback::device_name(&name))
            .map(|name| Device { id: None, name });
        // Chosen by the person, so it counts without a manifest too.
        who.icm = self.current().ok().map(|(icm, _)| Icm {
            name: icm.name,
            version: icm.version,
            path: icm.path,
        });
        if who.icm.is_some() && !offline {
            who.tools = self
                .status()
                .ok()
                .filter(|status| !status.tools.is_empty())
                .map(|status| tool_counts(&status));
        }
        let Some(origin) = self.config().cloud.map(|c| c.origin) else {
            who.kind = Some("none".into());
            who.cloud.state = Some(CloudState::NotConnected);
            return;
        };
        who.cloud.origin = Some(origin);
        if offline {
            return;
        }
        let status = match self.cloud_status() {
            Ok(status) => status,
            Err(error) => {
                who.cloud.state = Some(CloudState::Unreachable);
                who.note = Some(error.to_string());
                return;
            }
        };
        match status {
            CloudStatus::NotConnected => {
                who.cloud = Cloud {
                    origin: None,
                    state: Some(CloudState::NotConnected),
                };
                who.kind = Some("none".into());
            }
            CloudStatus::Connected {
                origin,
                credential,
                person,
                device,
            } => {
                who.cloud = Cloud {
                    origin: Some(origin),
                    state: Some(CloudState::Connected),
                };
                who.kind = credential.map(|c| {
                    match c {
                        Credential::App => "app",
                        Credential::Runner => "runner",
                    }
                    .to_string()
                });
                who.person = person;
                if let Some(device) = device {
                    who.device = Some(Device {
                        id: Some(device.id),
                        name: device.name,
                    });
                }
            }
            CloudStatus::Revoked { origin, reason } => {
                who.cloud.origin = Some(origin);
                who.cloud.state = Some(CloudState::Revoked);
                who.note = Some(reason);
            }
            CloudStatus::Expired { origin, reason } => {
                who.cloud.origin = Some(origin);
                who.cloud.state = Some(CloudState::Expired);
                who.note = Some(reason);
            }
            CloudStatus::Unreachable { origin, reason } => {
                who.cloud.origin = Some(origin);
                who.cloud.state = Some(CloudState::Unreachable);
                who.note = Some(reason);
            }
        }
    }
}

/// The ICM whose folder holds `dir`: the first folder upward with a manifest.
/// Nobody chose a folder in a sandbox, so the manifest is the only mark there:
/// an ICM without one is not found. `_system` belongs to the ICM above it, even
/// when the manifest lies right there.
fn icm_around(dir: &Path) -> Option<Icm> {
    let mut folders = dir
        .ancestors()
        .filter(|folder| !folder.ends_with("_system"));
    folders.find_map(|folder| {
        let path = manifest::find(folder).ok()??;
        let manifest = manifest::read(folder, Some(&path)).ok()?;
        Some(Icm {
            name: manifest.name,
            version: manifest.version,
            path: folder.to_path_buf(),
        })
    })
}

/// Ready: installed and signed in (or no sign-in needed). Open: the rest.
fn tool_counts(status: &Status) -> (usize, usize) {
    let ready = status
        .tools
        .iter()
        .filter(|tool| {
            matches!(
                tool.install,
                InstallState::Installed { .. }
                    | InstallState::UpdateAvailable { .. }
                    | InstallState::NewerThanPinned { .. }
                    | InstallState::ManagedByIcm
            ) && matches!(tool.auth, AuthState::SignedIn | AuthState::NotNeeded)
        })
        .count();
    (ready, status.tools.len() - ready)
}

fn text_at(value: &Value, pointer: &str) -> Option<String> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn kind_text(kind: &str) -> String {
    match kind {
        "run" => "Lauf".into(),
        "person" => "Person".into(),
        "agent" => "Agent".into(),
        "app" => "App".into(),
        "runner" => "Runner".into(),
        "none" => "Keine Anmeldung".into(),
        other => printable(other),
    }
}

/// `whoami` as lines for a person. Everything the Hub or the cloud named goes
/// through `printable`.
pub fn text(who: &Whoami) -> String {
    let mut lines = Vec::new();
    lines.push(match (who.environment, &who.sandbox, &who.device) {
        (Environment::Sandbox, Some(sandbox), _) => format!(
            "Umgebung: Sandbox «{}» ({})",
            printable(&sandbox.name),
            printable(&sandbox.id)
        ),
        (Environment::Sandbox, None, _) => "Umgebung: Sandbox".into(),
        (Environment::Device, _, Some(device)) => {
            format!("Umgebung: Gerät «{}»", printable(&device.name))
        }
        (Environment::Device, _, None) => "Umgebung: Gerät".into(),
    });
    if let Some(kind) = &who.kind {
        lines.push(format!("Art: {}", kind_text(kind)));
    }
    if let Some(person) = &who.person {
        lines.push(format!(
            "Für: {} ({})",
            printable(&person.name),
            printable(&person.email)
        ));
    } else if let Some(agent) = &who.agent {
        lines.push(format!("Für: Agentenkonto «{}»", printable(&agent.name)));
    }
    let origin = who.cloud.origin.as_deref().map(printable);
    let note = who.note.as_deref().map(printable);
    let mut after = None;
    lines.push(match (who.cloud.state, origin) {
        (Some(CloudState::Connected), Some(origin)) => {
            after = note;
            format!("Cloud: {origin}")
        }
        (Some(CloudState::Connected), None) => {
            after = note;
            "Cloud: verbunden".into()
        }
        (None, Some(origin)) => format!("Cloud: {origin} (nicht gefragt)"),
        (None, None) | (Some(CloudState::NotConnected), _) => match note {
            Some(note) => format!("Cloud: nicht verbunden. {note}"),
            None => "Cloud: nicht verbunden".into(),
        },
        (Some(CloudState::Unreachable), Some(origin)) => match note {
            Some(note) => format!("Cloud: {origin}, gerade nicht erreichbar ({note})"),
            None => format!("Cloud: {origin}, gerade nicht erreichbar"),
        },
        (Some(CloudState::Unreachable), None) => match note {
            Some(note) => format!("Cloud: nicht erreichbar. {note}"),
            None => "Cloud: nicht erreichbar".into(),
        },
        (Some(CloudState::Revoked | CloudState::Expired), origin) => {
            let origin = origin.unwrap_or_default();
            match note {
                Some(note) => format!("Cloud: {origin}. {note}"),
                None => format!("Cloud: {origin}, abgemeldet"),
            }
        }
    });
    if let Some(after) = after {
        lines.push(after);
    }
    if let Some(icm) = &who.icm {
        let version = icm
            .version
            .as_deref()
            .map(|v| format!(" {}", printable(v)))
            .unwrap_or_default();
        lines.push(format!(
            "Workspace: {}{version} ({})",
            printable(&icm.name),
            printable(&icm.path.display().to_string())
        ));
    }
    if let Some((ready, open)) = who.tools {
        lines.push(format!("Werkzeuge: {ready} bereit, {open} offen"));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}
