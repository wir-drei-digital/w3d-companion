//! The state of each tool: where it is, which version, what the target is, and
//! whether it is signed in.
use crate::auth::LoginNeeds;
use crate::config::{configure_key, Cache, Latest};
use crate::manifest::{Auth, BadTool, Hint, Source, Tool, NO_MANIFEST};
use crate::ports::{Command, Env, Http, HttpRequest, Os, Runner};
use semver::Version;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long `version` and `auth status` may take before they count as hanging.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long an answer about the newest release holds (six hours).
pub const LATEST_TTL: u64 = 6 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum InstallState {
    Missing,
    Installed {
        version: Version,
        path: PathBuf,
    },
    /// Found only in the old ICM folder, not in `~/.icm/bin`.
    Elsewhere {
        version: Version,
        path: PathBuf,
    },
    UpdateAvailable {
        version: Version,
        path: PathBuf,
    },
    /// Newer than the version the manifest is tested with. Never downgraded on its own.
    NewerThanPinned {
        version: Version,
        path: PathBuf,
    },
    ManagedByIcm,
    Unreadable {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AuthState {
    SignedIn,
    SignedOut,
    NotNeeded,
    Unknown { reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolStatus {
    pub id: String,
    pub title: String,
    pub description: String,
    pub install: InstallState,
    pub target: Option<Version>,
    pub auth: AuthState,
    /// What a sign-in needs from the person, so a window knows whether to ask
    /// for a key before it calls `login`.
    pub login: LoginNeeds,
    /// Whether `update --all` takes this tool (see `update_waits`).
    pub update_waits: bool,
    pub hints: Vec<Hint>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IcmInfo {
    pub name: String,
    pub version: Option<String>,
    pub path: PathBuf,
    /// `None` when the ICM has no manifest: it then names no tools.
    pub manifest: Option<PathBuf>,
}

impl IcmInfo {
    /// The sentence for the person when the ICM has no manifest.
    pub fn without_manifest(&self) -> Option<&'static str> {
        self.manifest.is_none().then_some(NO_MANIFEST)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    pub icm: IcmInfo,
    /// The address of the connected cloud, from the config. No network.
    pub cloud: Option<String>,
    pub tools: Vec<ToolStatus>,
    pub hints: Vec<Hint>,
}

/// Whether an update waits: older than the target in our folder, or older than
/// the target elsewhere. The one rule for `update --all` and for the window.
pub fn update_waits(install: &InstallState, target: Option<&Version>) -> bool {
    match (install, target) {
        (InstallState::UpdateAvailable { .. }, _) => true,
        (InstallState::Elsewhere { version, .. }, Some(target)) => version < target,
        _ => false,
    }
}

/// `<home>/.icm/bin`
pub fn bin_dir(env: &dyn Env) -> PathBuf {
    env.home().join(".icm").join("bin")
}

/// The folders where ICMs kept their CLIs before this tool.
pub fn legacy_dirs(env: &dyn Env) -> Vec<PathBuf> {
    match env.os() {
        Os::Mac => vec![env
            .home()
            .join("Library")
            .join("Application Support")
            .join("icm")],
        // On Windows the old folder is `%USERPROFILE%\.icm\bin`, the same as ours.
        Os::Windows | Os::Linux => Vec::new(),
    }
}

/// The first version number of the first line: `m365 0.1.0`,
/// `twentycrm 0.1.0 (tested against Twenty 1.2)`, `v1.2.3`.
pub fn parse_version(output: &str) -> Option<Version> {
    let line = output.lines().find(|l| !l.trim().is_empty())?;
    line.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ';' | '/' | ':'))
        .filter_map(|token| {
            let token = token.trim_start_matches(['v', 'V']);
            let token = token.trim_end_matches(['.', '-']);
            Version::parse(token).ok()
        })
        .next()
}

/// Our CLIs answer `auth status` with one line of JSON: signed in is
/// `signed_in: true`, or a `mode` other than `none` with no `missing`.
pub fn parse_auth(output: &crate::ports::Output) -> AuthState {
    if !output.success() {
        let code = output
            .code
            .map(|c| c.to_string())
            .unwrap_or_else(|| "ohne Code".into());
        return AuthState::Unknown {
            reason: format!(
                "Die Abfrage der Anmeldung endete mit {code}{}",
                first_line(&output.stderr)
                    .map(|l| format!(": {l}"))
                    .unwrap_or_default()
            ),
        };
    }
    let json = output
        .stdout
        .lines()
        .find_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok())
        .filter(|v| v.is_object());
    let Some(json) = json else {
        return AuthState::Unknown {
            reason: "Die Abfrage der Anmeldung gab kein JSON zurück.".into(),
        };
    };
    if let Some(signed_in) = json.get("signed_in").and_then(|v| v.as_bool()) {
        return if signed_in {
            AuthState::SignedIn
        } else {
            AuthState::SignedOut
        };
    }
    match json.get("mode").and_then(|v| v.as_str()) {
        Some("none") => AuthState::SignedOut,
        Some(_) => {
            let missing = json
                .get("missing")
                .and_then(|m| m.as_array())
                .map(|a| !a.is_empty())
                .unwrap_or(false);
            if missing {
                AuthState::SignedOut
            } else {
                AuthState::SignedIn
            }
        }
        None => AuthState::Unknown {
            reason: "Die Antwort nennt weder signed_in noch mode.".into(),
        },
    }
}

pub(crate) fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(300).collect())
}

/// Where a program was found and its version.
pub struct Found {
    pub path: PathBuf,
    pub in_bin_dir: bool,
    pub version: Result<Version, String>,
}

/// Looks for the program of a tool in `~/.icm/bin`, then in the old ICM
/// folder, and reads its version. A manifest is untrusted input: its commands
/// run only on a program in these two folders, so nothing else is looked at
/// (no `PATH`), and a tool the ICM brings itself is never started.
pub fn locate(env: &dyn Env, runner: &dyn Runner, tool: &Tool, timeout: Duration) -> Option<Found> {
    let (path, in_bin_dir) = find_program(env, tool)?;
    let version = read_version(runner, &path, timeout);
    Some(Found {
        path,
        in_bin_dir,
        version,
    })
}

/// Where the program of a tool lies, without starting it: `~/.icm/bin` first,
/// then the old ICM folder. `None` for a tool the ICM brings itself.
pub fn find_program(env: &dyn Env, tool: &Tool) -> Option<(PathBuf, bool)> {
    if tool.source == Source::Icm {
        return None;
    }
    let file = tool.file_name(env.os());
    let ours = bin_dir(env);
    let mut candidates = vec![(ours.join(&file), true)];
    for dir in legacy_dirs(env) {
        if dir != ours {
            candidates.push((dir.join(&file), false));
        }
    }
    candidates.into_iter().find(|(p, _)| plain_file(p))
}

/// A regular file, not a link: a link in our folders could point anywhere, so
/// it is never run (the tool counts as not installed). Our own install writes
/// plain files only.
fn plain_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
}

/// Whether `program` lies in one of the two folders tools run from.
pub fn runs_from_our_folders(env: &dyn Env, program: &Path) -> bool {
    plain_file(program)
        && std::iter::once(bin_dir(env))
            .chain(legacy_dirs(env))
            .any(|dir| program.parent() == Some(dir.as_path()))
}

pub fn read_version(
    runner: &dyn Runner,
    path: &Path,
    timeout: Duration,
) -> Result<Version, String> {
    let output = runner
        .run(&Command {
            program: path.to_path_buf(),
            args: vec!["version".into()],
            stdin: None,
            stream: false,
            on_line: None,
            timeout,
            cancel: None,
            env: Vec::new(),
        })
        .map_err(|e| format!("{} version ist gescheitert: {e}", path.display()))?;
    if !output.success() {
        return Err(format!("{} version ist gescheitert.", path.display()));
    }
    parse_version(&output.stdout)
        .ok_or_else(|| format!("{} version nennt keine Versionsnummer.", path.display()))
}

/// The newest release from `https://github.com/<repo>/releases/latest`, which
/// redirects to `.../releases/tag/v<version>`.
pub fn fetch_latest(http: &dyn Http, repo: &str) -> Result<Version, String> {
    let url = format!("https://github.com/{repo}/releases/latest");
    let response = http.send(&HttpRequest::get(&url))?;
    let location = match (response.status, response.location) {
        (300..=399, Some(location)) => location,
        (status, _) => return Err(format!("GitHub antwortete auf {url} mit {status}.")),
    };
    let tag = location
        .split("/releases/tag/")
        .nth(1)
        .ok_or_else(|| format!("GitHub nennt für {repo} kein Release."))?;
    Version::parse(tag.trim_start_matches('v').trim_end_matches('/')).map_err(|_| {
        format!("Das neuste Release von {repo} heisst {tag}, das ist keine Versionsnummer.")
    })
}

/// The target of a tool: the version of the manifest, else the newest release,
/// asked at most every six hours; without network the last answer counts.
pub fn target(
    env: &dyn Env,
    http: &dyn Http,
    cache: &mut Cache,
    tool: &Tool,
    hints: &mut Vec<Hint>,
) -> Option<Version> {
    if let Some(v) = &tool.version {
        return Some(v.clone());
    }
    let Source::GithubRelease { repo, .. } = &tool.source else {
        return None;
    };
    let now = env.now();
    let cached = cache.latest.get(repo).cloned();
    if let Some(entry) = &cached {
        if now.saturating_sub(entry.checked_at) < LATEST_TTL {
            if let Ok(v) = Version::parse(&entry.version) {
                return Some(v);
            }
        }
    }
    match fetch_latest(http, repo) {
        Ok(version) => {
            cache.latest.insert(
                repo.clone(),
                Latest {
                    version: version.to_string(),
                    checked_at: now,
                },
            );
            hints.push(Hint::new(
                "latest_release",
                format!("Das Manifest nennt keine Version, Ziel ist das neuste Release {version}."),
            ));
            Some(version)
        }
        Err(reason) => match cached.and_then(|c| Version::parse(&c.version).ok()) {
            Some(version) => {
                hints.push(Hint::new(
                    "latest_stale",
                    format!("GitHub ist nicht erreichbar ({reason}). Ziel ist die letzte bekannte Version {version}."),
                ));
                Some(version)
            }
            None => {
                hints.push(Hint::new(
                    "no_target",
                    format!("Das Manifest nennt keine Version und GitHub ist nicht erreichbar ({reason}). Das Ziel ist unbekannt."),
                ));
                None
            }
        },
    }
}

/// The hint of a tool the ICM brings itself and that names a sign-in.
pub const ICM_AUTH: &str = "Die Anmeldung prüft der Workspace selbst.";

pub fn tool_status(
    env: &dyn Env,
    http: &dyn Http,
    runner: &dyn Runner,
    cache: &mut Cache,
    icm: &Path,
    tool: &Tool,
    timeout: Duration,
) -> ToolStatus {
    let mut hints = tool.hints.clone();
    if tool.source == Source::Icm {
        // Listed only: the ICM brings and checks it, w3d never starts it.
        if tool.auth != Auth::None {
            hints.push(Hint::new("icm_auth", ICM_AUTH));
        }
        return ToolStatus {
            id: tool.id.clone(),
            title: tool.title.clone(),
            description: tool.description.clone(),
            install: InstallState::ManagedByIcm,
            target: None,
            auth: AuthState::NotNeeded,
            login: LoginNeeds::Nothing,
            update_waits: false,
            hints,
        };
    }
    if let Some(message) = cache.configure.get(&configure_key(icm, &tool.id)) {
        hints.push(Hint::new("configure_failed", message.clone()));
    }
    let found = locate(env, runner, tool, timeout);

    let (install, target) = match &tool.source {
        Source::Icm => (InstallState::ManagedByIcm, None),
        Source::GithubRelease { .. } => {
            let target = target(env, http, cache, tool, &mut hints);
            let install = match &found {
                None => InstallState::Missing,
                Some(Found {
                    version: Err(reason),
                    ..
                }) => InstallState::Unreadable {
                    reason: reason.clone(),
                },
                Some(Found {
                    path,
                    in_bin_dir: false,
                    version: Ok(version),
                }) => InstallState::Elsewhere {
                    version: version.clone(),
                    path: path.clone(),
                },
                Some(Found {
                    path,
                    in_bin_dir: true,
                    version: Ok(version),
                }) => {
                    let (version, path) = (version.clone(), path.clone());
                    match &target {
                        Some(t) if version < *t => InstallState::UpdateAvailable { version, path },
                        Some(t) if version > *t && tool.version.is_some() => {
                            InstallState::NewerThanPinned { version, path }
                        }
                        _ => InstallState::Installed { version, path },
                    }
                }
            };
            (install, target)
        }
    };

    let auth = match (&tool.auth, &found) {
        (Auth::None, _) => AuthState::NotNeeded,
        (_, None) => AuthState::Unknown {
            reason: "Das Programm ist nicht installiert.".into(),
        },
        (auth, Some(found)) => {
            let commands = auth.commands().expect("auth with commands");
            match runner.run(&Command {
                program: found.path.clone(),
                args: commands.status.clone(),
                stdin: None,
                stream: false,
                on_line: None,
                timeout,
                cancel: None,
                env: Vec::new(),
            }) {
                Ok(output) => parse_auth(&output),
                Err(e) => AuthState::Unknown {
                    reason: format!("Die Abfrage der Anmeldung ist gescheitert: {e}"),
                },
            }
        }
    };

    let waits = update_waits(&install, target.as_ref());
    ToolStatus {
        id: tool.id.clone(),
        title: tool.title.clone(),
        description: tool.description.clone(),
        install,
        target,
        auth,
        login: LoginNeeds::of(&tool.auth),
        update_waits: waits,
        hints,
    }
}

pub fn bad_status(bad: &BadTool) -> ToolStatus {
    ToolStatus {
        id: bad.id.clone(),
        title: bad.title.clone(),
        description: bad.description.clone(),
        install: InstallState::Unreadable {
            reason: bad.reason.clone(),
        },
        target: None,
        auth: AuthState::Unknown {
            reason: "Der Eintrag im Manifest ist nicht lesbar.".into(),
        },
        login: LoginNeeds::Nothing,
        update_waits: false,
        hints: Vec::new(),
    }
}
