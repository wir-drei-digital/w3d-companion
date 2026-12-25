//! Fetching an ICM onto this machine. The Hub names the candidates
//! (`GET /api/icms`: name and HTTPS remote of each ICM of the customer); the
//! clone runs against the ICM's own git remote with the system's `git`.
//!
//! An ICM in the git of the connected cloud (`cloud_git::is_own_remote`) is
//! fetched with the sign-in of this machine: the clone gets a credential helper
//! in its own config, and git asks it for a token on every fetch and push. For
//! any other server the person's own sign-in there counts (credential helper,
//! SSH agent, the browser prompt of the git host), and `w3d` has no part in it.
//!
//! Only a remote from the Hub's list is cloned, only over `https://`, without a
//! shell and with the remote after `--`, so it can never be read as an option.
//! A half clone this call created is removed again; a folder that was not
//! empty is never touched.
use crate::cloud_git::{self, Stop};
use crate::ports::{printable, Command, LineSink, Os};
use crate::status::IcmInfo;
use crate::{App, Error, Hint};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// How long a clone may take before it is stopped.
pub const CLONE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Where the ICM goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// Exactly this folder; it must not exist or be empty.
    Folder(PathBuf),
    /// A new folder named after the ICM (`folder_name`) inside this one, as
    /// the window does after the person picked a place.
    Inside(PathBuf),
}

#[derive(Debug, Clone, Default)]
pub struct FetchOptions {
    /// Run from a terminal: git may ask there for a sign-in at a server that
    /// is not the connected cloud. From the window it may not
    /// (`GIT_TERMINAL_PROMPT=0`), so it uses the credential helper or fails
    /// with a sentence instead of waiting for a prompt nobody sees.
    pub interactive: bool,
    /// Where the lines of git go while it runs; without one, to standard error.
    pub on_line: Option<LineSink>,
}

const GIT_MISSING: &str = "Auf diesem Rechner fehlt git. Die App holt ein ICM mit git. Installiere es (auf dem Mac mit den Entwicklerwerkzeugen von Apple, unter Windows von git-scm.com) und hol das ICM dann noch einmal.";

/// The remote, if it is a plain `https://` address with a host and a path, no
/// user or password, no query or fragment. The reason never repeats the input.
pub fn check_remote(remote: &str) -> Result<String, String> {
    let refuse = |why: &str| Err(why.to_string());
    if remote.is_empty() {
        return refuse("Die Cloud nennt keine Adresse.");
    }
    if remote.starts_with('-') || remote.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return refuse("Die Adresse ist keine Adresse eines Servers.");
    }
    let Ok(url) = url::Url::parse(remote) else {
        return refuse("Die Adresse ist keine gültige Adresse.");
    };
    if url.scheme() != "https" {
        return refuse("Die Adresse beginnt nicht mit https://.");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return refuse("In der Adresse stehen Zugangsdaten.");
    }
    if url.host_str().is_none_or(str::is_empty) {
        return refuse("Der Adresse fehlt der Server.");
    }
    if url.path().len() <= 1 {
        return refuse("Der Adresse fehlt der Pfad zum ICM.");
    }
    if url.query().is_some() || url.fragment().is_some() {
        return refuse("Die Adresse trägt einen Zusatz nach ? oder #.");
    }
    Ok(remote.to_string())
}

/// A folder name for an ICM: lower case, umlauts spelled out, anything else
/// than letters and digits a `-`. Never empty, never `.` or `..`.
pub fn folder_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        match c {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            c if c.is_ascii_alphanumeric() => out.push(c),
            _ => {
                if !out.ends_with('-') {
                    out.push('-');
                }
            }
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "icm".into()
    } else {
        trimmed.to_string()
    }
}

/// The `git` of the system: in `PATH` (absolute entries only), then in the
/// folders where it usually lies. `None` when there is none.
pub fn find_git(env: &dyn crate::ports::Env) -> Option<PathBuf> {
    let name = if env.os() == Os::Windows {
        "git.exe"
    } else {
        "git"
    };
    env.path()
        .into_iter()
        .filter(|dir| dir.is_absolute())
        .chain(env.known_program_dirs())
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// What the folder holds before the clone.
enum Before {
    /// Not there: git creates it, and a failure removes it again.
    Missing,
    /// There and empty: a failure empties it again.
    Empty,
}

fn check_folder(folder: &Path) -> Result<Before, Error> {
    let shown = folder.display();
    match std::fs::symlink_metadata(folder) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Before::Missing),
        Err(e) => Err(Error::failed(format!(
            "Der Ordner {shown} lässt sich nicht lesen: {e}"
        ))),
        Ok(meta) if !meta.is_dir() => Err(Error::failed(format!(
            "Unter {shown} liegt schon etwas, das kein Ordner ist. Wähle einen leeren oder neuen Ordner."
        ))),
        Ok(_) => {
            let mut entries = std::fs::read_dir(folder).map_err(|e| {
                Error::failed(format!("Der Ordner {shown} lässt sich nicht lesen: {e}"))
            })?;
            if entries.next().is_some() {
                Err(Error::failed(format!(
                    "Der Ordner {shown} ist nicht leer. Wähle einen leeren oder neuen Ordner, dann bleibt alles, was schon dort liegt, unberührt."
                )))
            } else {
                Ok(Before::Empty)
            }
        }
    }
}

/// Puts the folder back as it was before the clone.
fn clean_up(folder: &Path, before: &Before) {
    match before {
        Before::Missing => {
            let _ = std::fs::remove_dir_all(folder);
        }
        Before::Empty => {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                let _ = if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    std::fs::remove_dir_all(&path)
                } else {
                    std::fs::remove_file(&path)
                };
            }
        }
    }
}

/// Only the stand-in of the Mac answered, not git itself.
fn git_is_missing(stderr: &str) -> bool {
    let lower = stderr.to_lowercase();
    [
        "xcrun: error",
        "invalid active developer path",
        "no developer tools were found",
    ]
    .iter()
    .any(|n| lower.contains(n))
}

/// The sentence for a clone from the git of the connected cloud that failed.
/// Reads only what git itself says (in English, `LC_ALL=C`) and never shows a
/// line of it: a server may have written into it.
fn own_failure(stderr: &str, name: &str, origin: &str, host: &str) -> String {
    if git_is_missing(stderr) {
        return GIT_MISSING.into();
    }
    if let Some(sentence) = Stop::ALL
        .iter()
        .map(|stop| stop.sentence(origin))
        .find(|sentence| stderr.contains(sentence.as_str()))
    {
        return format!("«{name}» ist nicht geholt. {sentence}");
    }
    let said: Vec<String> = stderr
        .lines()
        .filter(|l| l.starts_with("fatal: ") || l.starts_with("error: "))
        .map(str::to_lowercase)
        .collect();
    let has = |needles: &[&str]| {
        said.iter()
            .any(|line| needles.iter().any(|n| line.contains(n)))
    };
    if has(&["authentication failed", "returned error: 401"]) {
        return format!(
            "Die Cloud hat die Anmeldung dieses Rechners nicht angenommen. Verbinde ihn neu mit «w3d cloud connect {origin}» und hol «{name}» dann noch einmal."
        );
    }
    if has(&[
        "told us to quit",
        "could not read username",
        "could not read password",
    ]) {
        return format!(
            "git hat für «{name}» von w3d keine Anmeldung bekommen. Prüf, ob w3d auf diesem Rechner die neueste Version ist, und hol es dann noch einmal."
        );
    }
    if has(&["' not found", "returned error: 403", "returned error: 404"]) {
        return format!(
            "Du hast keinen Zugang zu «{name}», oder die Cloud hat dieses ICM nicht mehr. Bitte die Person, die eure Cloud verwaltet, dir Zugang zu geben."
        );
    }
    if has(&["returned error: 429", "returned error: 503", "rate limit"]) {
        return format!(
            "Die Cloud ist gerade ausgelastet. Warte einen Moment und hol «{name}» dann noch einmal."
        );
    }
    // git follows no redirect of this host (`cloud_git::clone_settings`).
    if has(&["returned error: 30"]) {
        return format!(
            "{host} verweist git an eine andere Adresse. Dorthin geht w3d nicht, weil deine Anmeldung nur für die Cloud gilt. Melde das der Person, die eure Cloud verwaltet, und hol «{name}» später noch einmal."
        );
    }
    if has(&["unable to access", "rpc failed", "early eof", "hung up"]) {
        return format!(
            "{host} ist gerade nicht erreichbar. Prüf deine Verbindung zum Netz und hol «{name}» dann noch einmal."
        );
    }
    format!(
        "git konnte «{name}» nicht holen. Was git dazu schreibt, siehst du im Terminal mit: w3d cloud fetch"
    )
}

/// The sentence for a clone git ended with an error, read from what it printed.
fn failure(stderr: &str, name: &str, host: &str) -> String {
    let lower = stderr.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| lower.contains(n));
    if git_is_missing(stderr) {
        return GIT_MISSING.into();
    }
    if has(&[
        "could not read username",
        "could not read password",
        "terminal prompts disabled",
        "authentication failed",
        "access denied",
        "invalid username or password",
        "returned error: 401",
    ]) {
        return format!(
            "Die Anmeldung bei {host} hat nicht geklappt oder wurde abgelehnt. Melde dich bei {host} mit git an, etwa über den Browser oder deinen Schlüssel, und hol «{name}» dann noch einmal."
        );
    }
    if has(&[
        "repository not found",
        "not found",
        "returned error: 403",
        "returned error: 404",
        "permission denied",
    ]) {
        return format!(
            "Du hast keinen Zugang zu «{name}» auf {host}. Bitte die Person, die eure Cloud verwaltet, dir dort Zugang zu geben."
        );
    }
    if has(&[
        "could not resolve host",
        "failed to connect",
        "connection timed out",
        "connection refused",
        "unable to access",
    ]) {
        return format!(
            "{host} ist gerade nicht erreichbar. Prüf deine Verbindung zum Netz und hol «{name}» dann noch einmal."
        );
    }
    let last = stderr
        .lines()
        .map(printable)
        .rfind(|l| !l.trim().is_empty())
        .unwrap_or_default();
    let last: String = last.chars().take(300).collect();
    format!("git konnte «{name}» nicht holen: {last}")
}

impl App {
    /// Fetches the ICM `which` (its name or id in the Hub's list) with
    /// `git clone` from its own remote, and makes the folder the ICM of the
    /// app. Only a remote of the list, only over https. A clone from the git of
    /// the connected cloud carries the helper for its token in its own config,
    /// so `git pull` and `git push` work there afterwards, and the address the
    /// cloud takes commits from. When the cloud names none, a note says so
    /// (`take_notes`).
    pub fn cloud_fetch(
        &self,
        which: &str,
        target: Target,
        options: FetchOptions,
    ) -> Result<IcmInfo, Error> {
        let list = self.cloud_icms()?;
        let shown = printable(which);
        let Some(icm) = list
            .icms
            .iter()
            .find(|icm| icm.id == which || icm.name == which)
        else {
            if list.icms.is_empty() {
                let why: Vec<String> = list.hints.iter().map(|h| h.message.clone()).collect();
                return Err(Error::failed(format!(
                    "Die App kann «{shown}» nicht holen, weil sie keine Liste der Cloud hat. {}",
                    why.join(" ")
                )));
            }
            let names: Vec<&str> = list.icms.iter().map(|i| i.name.as_str()).collect();
            return Err(Error::failed(format!(
                "Die Cloud nennt kein ICM «{shown}». Sie nennt: {}.",
                printable(&names.join(", "))
            )));
        };
        let name = printable(&icm.name);
        let remote = check_remote(icm.remote_url.as_deref().unwrap_or("")).map_err(|why| {
            Error::failed(format!(
                "«{name}» hat keine Adresse, von der die App holen darf. {why} Die App holt nur über https."
            ))
        })?;
        let host = url::Url::parse(&remote)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default();

        let folder = match target {
            Target::Folder(folder) => folder,
            Target::Inside(place) => place.join(folder_name(&icm.name)),
        };
        let folder = std::path::absolute(&folder).map_err(|e| {
            Error::failed(format!(
                "Der Ordner {} lässt sich nicht finden: {e}",
                folder.display()
            ))
        })?;
        let before = check_folder(&folder)?;
        let Some(folder_arg) = folder.to_str().map(str::to_string) else {
            return Err(Error::failed(format!(
                "Der Ordner {} hat Zeichen im Namen, die git nicht sicher bekommt. Wähle einen anderen.",
                folder.display()
            )));
        };
        let git = find_git(self.env.as_ref()).ok_or_else(|| Error::failed(GIT_MISSING))?;

        let own = self
            .config()
            .cloud
            .map(|c| c.origin)
            .filter(|origin| cloud_git::is_own_remote(origin, &remote));
        let mut args = vec!["clone".to_string()];
        let mut env: Vec<(String, String)> = Vec::new();
        if own.is_some() || !options.interactive {
            env.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
        }
        if let Some(origin) = &own {
            for setting in self.helper_settings(origin, &name)? {
                args.extend(["-c".into(), setting]);
            }
            // No window that asks for a password either, and messages in
            // English for `own_failure`.
            env.push(("GIT_ASKPASS".into(), String::new()));
            env.push(("LC_ALL".into(), "C".into()));
        }
        args.extend(["--".into(), remote, folder_arg]);

        let cancel = Arc::new(AtomicBool::new(false));
        *self.fetch_cancel.lock().expect("fetch lock") = Some(cancel.clone());
        let result = self.runner.run(&Command {
            program: git.clone(),
            args,
            stdin: None,
            stream: true,
            on_line: options.on_line,
            timeout: CLONE_TIMEOUT,
            cancel: Some(cancel.clone()),
            env,
        });
        *self.fetch_cancel.lock().expect("fetch lock") = None;

        let failed = match result {
            Ok(output) if output.success() => None,
            Ok(output) => Some(match &own {
                Some(origin) => own_failure(&output.stderr, &name, origin, &host),
                None => failure(&output.stderr, &name, &host),
            }),
            Err(_) if cancel.load(Ordering::SeqCst) => Some(format!(
                "Das Holen von «{name}» ist abgebrochen. Was git schon geholt hatte, ist wieder weg."
            )),
            Err(e) if e.contains("nicht geantwortet") => Some(format!(
                "git hat «{name}» nach {} Minuten nicht fertig geholt und wurde beendet.",
                CLONE_TIMEOUT.as_secs() / 60
            )),
            Err(_) => Some(GIT_MISSING.into()),
        };
        if let Some(message) = failed {
            clean_up(&folder, &before);
            return Err(Error::failed(message));
        }
        if let Some(origin) = &own {
            if let Err(why) = self.set_committer(&git, &folder, origin, &name) {
                self.note(Hint::new("commit_address", why));
            }
        }
        self.use_icm(&folder).map_err(|e| match e {
            Error::NoManifest(_) => Error::failed(format!(
                "«{name}» liegt jetzt in {}, aber dort liegt keine icm.toml, weder am Stamm noch unter _system/. Die App kennt die Werkzeuge dieses ICM darum nicht.",
                folder.display()
            )),
            other => other,
        })
    }

    /// Writes name and address for commits into the config of the clone, each
    /// only where none stands there (a git template may have put one). `Err` is
    /// the sentence why the cloud will refuse own changes for now.
    fn set_committer(
        &self,
        git: &Path,
        folder: &Path,
        origin: &str,
        name: &str,
    ) -> Result<(), String> {
        let (person, address) = self.committer(origin).ok_or_else(|| {
            format!("Die Cloud hat nicht genannt, mit welcher Adresse du Änderungen an «{name}» machst, darum lehnt sie eigene Änderungen (git push) vorerst ab.")
        })?;
        let unwritten = || {
            format!("git konnte in «{name}» die Adresse {address} für deine Änderungen nicht eintragen, darum lehnt die Cloud eigene Änderungen (git push) vorerst ab.")
        };
        // The file by its name, so no GIT_DIR of a caller leads elsewhere.
        let file = folder.join(".git").join("config");
        let config = |args: &[&str]| {
            let mut all = vec!["config".to_string(), "--file".into()];
            all.push(file.to_str()?.to_string());
            all.extend(args.iter().map(|a| a.to_string()));
            let output = self.runner.run(&Command {
                program: git.to_path_buf(),
                args: all,
                stdin: None,
                stream: false,
                on_line: None,
                timeout: self.command_timeout,
                cancel: None,
                env: Vec::new(),
            });
            output.ok()
        };
        // `Ok(None)`: not set. Anything but «set» and «not set» stops.
        let standing = |key: &str| match config(&["--includes", "--get", key]) {
            Some(output) if output.success() => Ok(Some(output.stdout.trim_end().to_string())),
            Some(output) if output.code == Some(1) => Ok(None),
            _ => Err(unwritten()),
        };
        let write = |key: &str, value: &str| match config(&["--", key, value]) {
            Some(output) if output.success() => Ok(()),
            _ => Err(unwritten()),
        };
        if standing("user.name")?.is_none() {
            write("user.name", &person)?;
        }
        match standing("user.email")? {
            None => write("user.email", &address),
            Some(there) if there.eq_ignore_ascii_case(&address) => Ok(()),
            Some(there) => Err(format!(
                "In «{name}» steht schon die Adresse {}, vermutlich aus deiner Vorlage für git, darum lehnt die Cloud eigene Änderungen (git push) ab, bis dort {address} steht.",
                printable(&there)
            )),
        }
    }

    /// The settings of a clone from the cloud at `origin`, or the sentence that
    /// the program for them is not there.
    fn helper_settings(&self, origin: &str, name: &str) -> Result<[String; 4], Error> {
        let program = self.git_helper.as_deref();
        program
            .and_then(|p| cloud_git::clone_settings(self.env.os(), p, origin))
            .ok_or_else(|| {
                let place = program
                    .map(|p| format!(" unter {}", printable(&p.display().to_string())))
                    .unwrap_or_default();
                Error::failed(format!(
                    "Für «{name}» braucht git das Programm w3d, und die App findet es{place} nicht. Starte die App neu, dann legt sie es wieder an seinen Platz, oder installiere w3d neu."
                ))
            })
    }

    /// Stops the clone running now; `cloud_fetch` then fails with «abgebrochen»
    /// and removes what git had fetched.
    pub fn cancel_fetch(&self) {
        if let Some(cancel) = self.fetch_cancel.lock().expect("fetch lock").as_ref() {
            cancel.store(true, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_line_of_an_unknown_failure_is_shown_without_control_characters() {
        let text = failure(
            "Cloning into 'x'...\nfatal: \u{1b}[31mweird\u{1b}[0m thing\n\n",
            "Plan",
            "h",
        );
        assert_eq!(text, "git konnte «Plan» nicht holen: fatal: weird thing");
    }
}
