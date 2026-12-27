//! The core of `w3d`: manifest, tool status, install, sign-in and cloud. No
//! output, no window. Every effect on the outside goes through `ports`.
pub mod apps;
pub mod auth;
pub mod cloud;
pub mod cloud_git;
pub mod config;
pub mod fetch;
pub mod frame;
pub mod hub;
pub mod install;
#[cfg(any(target_os = "macos", windows))]
mod keychain;
pub mod lock;
pub mod loopback;
pub mod manifest;
pub mod path;
pub mod ports;
pub mod real;
pub mod release;
// Also in the tests on a Mac, but never in the program there.
#[cfg(any(target_os = "linux", all(test, unix)))]
mod sign_in_file;
pub mod status;
pub mod tools;
pub mod whoami;

use config::{Cache, Config};
use manifest::{Entry, Manifest};
use ports::{Browser, Env, Http, NoBrowser, Runner, Secrets};
use status::{IcmInfo, Status};
use std::path::{Path, PathBuf};

pub use manifest::Hint;
pub use ports::Secret;
pub use status::{AuthState, InstallState, ToolStatus};

/// The path without links. Windows puts `\\?\` in front of it, which nobody
/// can read and in which `cmd` does not start: on a drive it goes away again,
/// unless the path is too long for the plain form.
pub fn real_path(path: &Path) -> std::io::Result<PathBuf> {
    let real = std::fs::canonicalize(path)?;
    let plain = real
        .to_str()
        .filter(|_| cfg!(windows))
        .and_then(|text| text.strip_prefix(r"\\?\"))
        .filter(|text| text.as_bytes().get(1) == Some(&b':') && text.len() < 260)
        .map(PathBuf::from);
    Ok(plain.unwrap_or(real))
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum Error {
    #[error("Es ist kein Workspace gewählt. Wähle einen mit: w3d workspace use <ordner>")]
    NoIcm,
    #[error("Den Ordner {0} deines Workspace gibt es nicht mehr. Wähle den Ordner neu, im Terminal mit: w3d workspace use <ordner>")]
    FolderGone(PathBuf),
    /// A tool was named, but the ICM has no manifest and so no tools.
    #[error("{}", manifest::NO_MANIFEST)]
    NoManifest,
    #[error("{0}")]
    BadManifest(String),
    #[error("Dieser Workspace verlangt schema {found}, w3d kennt nur schema {known}. Die App ist zu alt für diesen Workspace, aktualisiere sie.")]
    SchemaTooNew { found: i64, known: i64 },
    #[error("Der Workspace kennt kein Werkzeug «{0}».")]
    UnknownTool(String),
    #[error("{0}")]
    Failed(String),
}

impl Error {
    pub fn failed(message: impl Into<String>) -> Self {
        Error::Failed(message.into())
    }
}

/// How long setting a key, signing out and `configure` may take.
pub const COMMAND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
/// How long the person has for a sign-in in the browser.
pub const LOGIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

pub struct App {
    env: Box<dyn Env>,
    http: Box<dyn Http>,
    runner: Box<dyn Runner>,
    secrets: Box<dyn Secrets>,
    browser: Box<dyn Browser>,
    pending: std::sync::Mutex<Option<cloud::Pending>>,
    /// The sign-in at the cloud in the browser; one at a time.
    sign_in: std::sync::Mutex<cloud::SignIn>,
    /// The access token of the cloud, only in memory: the cloud and the token.
    access: std::sync::Mutex<Option<(String, ports::Secret)>>,
    callback_timeout: std::time::Duration,
    probe_timeout: std::time::Duration,
    command_timeout: std::time::Duration,
    login_timeout: std::time::Duration,
    lock_wait: std::time::Duration,
    /// How often and how long `w3d app publish` and `back` look at the version.
    follow: apps::Follow,
    /// The cancel switch of the sign-in in the browser running now. Also the
    /// lock that lets only one such sign-in run at a time.
    login_cancel: std::sync::Mutex<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    /// The cancel switch of the clone running now (`cloud_fetch`).
    fetch_cancel: std::sync::Mutex<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    /// The `w3d` git asks for the token of the cloud (`cloud_git`).
    git_helper: Option<PathBuf>,
    /// Sentences for the next status (a broken config that went aside, a clone
    /// the cloud takes no commits from).
    notes: std::sync::Mutex<Vec<Hint>>,
}

impl App {
    pub fn new(
        env: Box<dyn Env>,
        http: Box<dyn Http>,
        runner: Box<dyn Runner>,
        secrets: Box<dyn Secrets>,
    ) -> App {
        App {
            env,
            http,
            runner,
            secrets,
            browser: Box::new(NoBrowser),
            pending: std::sync::Mutex::new(None),
            sign_in: Default::default(),
            access: Default::default(),
            callback_timeout: loopback::CALLBACK_TIMEOUT,
            probe_timeout: status::PROBE_TIMEOUT,
            command_timeout: COMMAND_TIMEOUT,
            login_timeout: LOGIN_TIMEOUT,
            lock_wait: lock::LOCK_WAIT,
            follow: apps::Follow::default(),
            login_cancel: Default::default(),
            fetch_cancel: Default::default(),
            git_helper: None,
            notes: Default::default(),
        }
    }

    /// How long `version` and `auth status` of a CLI may take (default 10 s).
    pub fn with_probe_timeout(mut self, timeout: std::time::Duration) -> App {
        self.probe_timeout = timeout;
        self
    }

    /// How long a sign-in in the browser may take (default 15 minutes).
    pub fn with_login_timeout(mut self, timeout: std::time::Duration) -> App {
        self.login_timeout = timeout;
        self
    }

    /// How long a call waits while another one changes the sign-in at the
    /// cloud (default `lock::LOCK_WAIT`, 45 s).
    pub fn with_lock_wait(mut self, wait: std::time::Duration) -> App {
        self.lock_wait = wait;
        self
    }

    /// How `w3d app publish` and `w3d app back` follow a version on its way
    /// (default every 2 s, for ten minutes).
    pub fn with_follow(mut self, follow: apps::Follow) -> App {
        self.follow = follow;
        self
    }

    /// The browser that opens the sign-in at the cloud. Without one the person
    /// gets the address to open by hand.
    pub fn with_browser(mut self, browser: Box<dyn Browser>) -> App {
        self.browser = browser;
        self
    }

    /// How long the sign-in at the cloud waits for the callback from the
    /// browser (default `loopback::CALLBACK_TIMEOUT`, ten minutes).
    pub fn with_callback_timeout(mut self, timeout: std::time::Duration) -> App {
        self.callback_timeout = timeout;
        self
    }

    /// The program `w3d` git calls for the token of the cloud, as an absolute
    /// path: the command names itself, the window the copy it put into
    /// `~/.icm/bin`. Without one no ICM of the cloud's own git is fetched.
    pub fn with_git_helper(mut self, program: PathBuf) -> App {
        self.git_helper = Some(program);
        self
    }

    /// Stops a sign-in in the browser that is running now; `login` then fails
    /// with «abgebrochen».
    pub fn cancel_login(&self) {
        if let Some(cancel) = self.login_cancel.lock().unwrap().as_ref() {
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// The config; a broken file leaves a sentence for the next status.
    pub(crate) fn config(&self) -> Config {
        let mut config = Config::load(self.env.as_ref());
        if let Some(broken) = config.broken.take() {
            self.note(Hint::new("config_broken", broken));
        }
        config
    }

    pub(crate) fn note(&self, note: Hint) {
        if let Ok(mut notes) = self.notes.lock() {
            notes.push(note);
        }
    }

    /// The sentences that wait for the next status, each once: for a command
    /// that ends without one.
    pub fn take_notes(&self) -> Vec<Hint> {
        self.notes
            .lock()
            .map(|mut notes| std::mem::take(&mut *notes))
            .unwrap_or_default()
    }

    /// Where the sign-in at the cloud lies and who can read it, as a sentence
    /// for the person after connecting; `None` on a system with a keychain.
    pub fn sign_in_place(&self) -> Option<String> {
        self.secrets.place()
    }

    /// Remembers the ICM in `folder` and makes it the current one.
    pub fn use_icm(&self, folder: &Path) -> Result<IcmInfo, Error> {
        let folder = real_path(folder).map_err(|e| {
            Error::failed(format!(
                "Den Ordner {} gibt es nicht: {e}",
                folder.display()
            ))
        })?;
        if !folder.is_dir() {
            return Err(Error::failed(format!(
                "{} ist kein Ordner. Wähle den Ordner, in dem dein Workspace liegt.",
                folder.display()
            )));
        }
        let (icm, _) = read_icm(&folder)?;
        let mut config = self.config();
        config.choose(folder);
        config.save(self.env.as_ref()).map_err(|e| {
            Error::failed(format!("Die Konfiguration liess sich nicht speichern: {e}"))
        })?;
        Ok(icm)
    }

    /// The current ICM and its manifest, read anew on each call: a `git pull`
    /// may bring the manifest or take it away.
    pub fn current(&self) -> Result<(IcmInfo, Manifest), Error> {
        let config = self.config();
        let folder = config.current_icm().ok_or(Error::NoIcm)?;
        still_there(folder)?;
        read_icm(folder)
    }

    pub fn status(&self) -> Result<Status, Error> {
        let (icm, manifest) = self.current()?;
        let mut cache = Cache::load(self.env.as_ref());
        let before = cache.clone();
        let tools = manifest
            .tools
            .iter()
            .map(|entry| self.entry_status(&icm.path, entry, &mut cache))
            .collect();
        if cache != before {
            // A cache that cannot be written only costs a request next time.
            let _ = cache.save(self.env.as_ref());
        }
        let cloud = self.config().cloud.map(|c| c.origin);
        let mut hints = manifest.hints;
        hints.append(&mut self.take_notes());
        Ok(Status {
            icm,
            cloud,
            tools,
            hints,
        })
    }

    /// The status of one tool of the current ICM.
    pub fn tool_status(&self, id: &str) -> Result<ToolStatus, Error> {
        let (icm, manifest) = self.current()?;
        let entry = find_entry(&icm, &manifest, id)?;
        let mut cache = Cache::load(self.env.as_ref());
        let status = self.entry_status(&icm.path, entry, &mut cache);
        let _ = cache.save(self.env.as_ref());
        Ok(status)
    }

    fn entry_status(&self, icm: &Path, entry: &Entry, cache: &mut Cache) -> ToolStatus {
        match entry {
            Entry::Tool(tool) => status::tool_status(
                self.env.as_ref(),
                self.http.as_ref(),
                self.runner.as_ref(),
                cache,
                icm,
                tool,
                self.probe_timeout,
            ),
            Entry::Bad(bad) => status::bad_status(bad),
        }
    }
}

/// The ICM in `folder`, which exists: with its manifest, or without tools.
fn read_icm(folder: &Path) -> Result<(IcmInfo, Manifest), Error> {
    let path = manifest::find(folder)?;
    let manifest = manifest::read(folder, path.as_deref())?;
    let icm = IcmInfo {
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        path: folder.to_path_buf(),
        manifest: path,
    };
    Ok((icm, manifest))
}

/// A chosen folder that is gone must not pass for an ICM without tools.
fn still_there(folder: &Path) -> Result<(), Error> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    match std::fs::metadata(folder) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Err(e) if !matches!(e.kind(), NotFound | NotADirectory) => Err(Error::failed(format!(
            "Der Ordner {} deines Workspace lässt sich nicht lesen: {e}",
            folder.display()
        ))),
        _ => Err(Error::FolderGone(folder.to_path_buf())),
    }
}

pub(crate) fn find_entry<'a>(
    icm: &IcmInfo,
    manifest: &'a Manifest,
    id: &str,
) -> Result<&'a Entry, Error> {
    if icm.manifest.is_none() {
        return Err(Error::NoManifest);
    }
    manifest
        .tools
        .iter()
        .find(|e| e.id() == id)
        .ok_or_else(|| Error::UnknownTool(id.to_string()))
}
