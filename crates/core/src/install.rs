//! Install and update: fetch the release, check the checksum, unpack into a
//! folder next to the target, then rename. The old program stays untouched
//! until the new one is checked. Never downgrades on its own, never touches
//! another location.
use crate::config::{configure_key, Cache};
use crate::manifest::{Entry, Hint, Source, Tool};
use crate::path::{self, PathChange};
use crate::ports::{Command, Os};
use crate::release;
use crate::status::{bin_dir, first_line, InstallState, ToolStatus};
use crate::{find_entry, App, Error};
use semver::Version;
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Installed,
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub id: String,
    pub action: Action,
    /// One sentence for the person.
    pub message: String,
    pub path: Option<PathChange>,
    pub status: ToolStatus,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Item {
    pub id: String,
    #[serde(flatten)]
    pub result: ItemResult,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum ItemResult {
    Done { report: Box<Report> },
    Failed { error: String },
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Install { pinned: bool },
    Update,
}

impl App {
    /// Installs a tool into `~/.icm/bin`: what is missing, older, or lies only
    /// elsewhere. With `pinned` it sets the version of the manifest, even when
    /// that is older than the installed one.
    pub fn install(&self, id: &str, pinned: bool) -> Result<Report, Error> {
        self.install_with(id, Mode::Install { pinned })
    }

    /// Brings an installed tool to its target. Never downgrades.
    pub fn update(&self, id: &str) -> Result<Report, Error> {
        self.install_with(id, Mode::Update)
    }

    /// `install --all`: every tool that is missing, older, or lies elsewhere.
    /// An unreadable tool is reported as failed with its reason.
    pub fn install_all(&self, pinned: bool) -> Result<Vec<Item>, Error> {
        self.all(
            |s| {
                matches!(
                    s.install,
                    InstallState::Missing | InstallState::UpdateAvailable { .. }
                ) || matches!(&s.install, InstallState::Elsewhere { version, .. }
                    if pinned || s.target.as_ref().is_none_or(|t| version <= t))
                    || (pinned && matches!(s.install, InstallState::NewerThanPinned { .. }))
            },
            Mode::Install { pinned },
            true,
        )
    }

    /// `update --all`: every tool with a waiting update (`update_waits`). An
    /// unreadable tool is skipped: it has nothing to update and its status
    /// already gives the reason.
    pub fn update_all(&self) -> Result<Vec<Item>, Error> {
        self.all(|s| s.update_waits, Mode::Update, false)
    }

    fn all(
        &self,
        wanted: impl Fn(&ToolStatus) -> bool,
        mode: Mode,
        report_unreadable: bool,
    ) -> Result<Vec<Item>, Error> {
        let status = self.status()?;
        Ok(status
            .tools
            .iter()
            .filter(|s| {
                wanted(s)
                    || (report_unreadable && matches!(s.install, InstallState::Unreadable { .. }))
            })
            .map(|s| Item {
                id: s.id.clone(),
                result: match &s.install {
                    InstallState::Unreadable { reason } => ItemResult::Failed {
                        error: format!("«{}» ist nicht lesbar: {reason}", s.title),
                    },
                    _ => match self.install_with(&s.id, mode) {
                        Ok(report) => ItemResult::Done {
                            report: Box::new(report),
                        },
                        Err(e) => ItemResult::Failed {
                            error: e.to_string(),
                        },
                    },
                },
            })
            .collect())
    }

    fn install_with(&self, id: &str, mode: Mode) -> Result<Report, Error> {
        let (icm, manifest) = self.current()?;
        let tool = match find_entry(&icm, &manifest, id)? {
            Entry::Tool(tool) => tool.as_ref().clone(),
            Entry::Bad(bad) => {
                return Err(Error::failed(format!(
                    "«{}» ist im Manifest nicht lesbar: {}",
                    bad.title, bad.reason
                )))
            }
        };
        let Source::GithubRelease { repo, .. } = &tool.source else {
            return Err(Error::failed(format!(
                "«{}» bringt der Workspace selbst mit, w3d installiert es nicht.",
                tool.title
            )));
        };
        let icm = icm.path;
        let status = self.tool_status(id)?;
        let pinned = mode == Mode::Install { pinned: true };
        let target = if pinned {
            tool.version.clone().ok_or_else(|| {
                Error::failed(format!(
                    "Das Manifest nennt für «{}» keine Version, --pinned braucht eine.",
                    tool.title
                ))
            })?
        } else {
            status.target.clone().ok_or_else(|| {
                Error::failed(format!(
                    "Für «{}» ist kein Ziel bekannt: Das Manifest nennt keine Version und GitHub ist nicht erreichbar.",
                    tool.title
                ))
            })?
        };

        let unchanged = |message: String| Report {
            id: id.to_string(),
            action: Action::Unchanged,
            message,
            path: None,
            status: status.clone(),
        };
        match &status.install {
            InstallState::Missing if mode == Mode::Update => {
                return Err(Error::failed(format!(
                    "«{}» ist nicht installiert. Installiere es mit: w3d install {id}",
                    tool.title
                )))
            }
            InstallState::Installed { version, path } if *version == target => {
                if status.hints.iter().any(|h| h.code == "configure_failed") {
                    // Current, but its setup failed last time: only the setup again.
                    self.note_configure(&icm, &tool, path);
                    let mut report = unchanged(format!(
                        "«{}» ist mit {version} aktuell, die Einrichtung lief erneut.",
                        tool.title
                    ));
                    report.status = self.tool_status(id)?;
                    return Ok(report);
                }
                return Ok(unchanged(format!(
                    "«{}» ist mit {version} aktuell.",
                    tool.title
                )));
            }
            // Never an older version in front of a newer one on its own: not
            // in ~/.icm/bin, and not in front of a newer one in the old folder.
            InstallState::NewerThanPinned { version, .. }
            | InstallState::Installed { version, .. }
            | InstallState::Elsewhere { version, .. }
                if *version > target && !pinned =>
            {
                let message = if tool.version.is_some() {
                    format!(
                        "«{}» ist mit {version} neuer als {target}, mit dem dieser Workspace geprüft ist. w3d stuft nicht von selbst zurück. Mit w3d install {id} --pinned setzt du es auf {target}.",
                        tool.title
                    )
                } else {
                    format!(
                        "«{}» ist mit {version} neuer als das neuste bekannte Release {target}. w3d stuft nicht zurück.",
                        tool.title
                    )
                };
                return Ok(unchanged(message));
            }
            _ => {}
        }

        let installed = self.fetch_and_place(&tool, repo, &target)?;
        self.note_configure(&icm, &tool, &installed);
        let path = path::ensure(self.env.as_ref());
        let status = self.tool_status(id)?;
        Ok(Report {
            id: id.to_string(),
            action: Action::Installed,
            message: format!(
                "«{}» {target} liegt in {}.",
                tool.title,
                installed.display()
            ),
            path: Some(path),
            status,
        })
    }

    /// Download, checksum and unpack into a folder next to `~/.icm/bin`, then
    /// rename over the program. On any failure the folder goes away and the old
    /// program stays as it was.
    fn fetch_and_place(
        &self,
        tool: &Tool,
        repo: &str,
        version: &Version,
    ) -> Result<PathBuf, Error> {
        let env = self.env.as_ref();
        let http = self.http.as_ref();
        let os = env.os();
        let arch = env.arch();
        let project = tool.project().unwrap_or(&tool.bin);
        let (file, kind) = release::asset_name(project, version, os, &arch);
        let fail =
            |m: String| Error::failed(format!("«{}» wurde nicht installiert. {m}", tool.title));

        let sums = release::fetch(http, &release::download_url(repo, version, "checksums.txt"))
            .and_then(|r| r.read_all())
            .map_err(|e| {
                fail(format!(
                    "checksums.txt des Release v{version} fehlt oder ist nicht lesbar: {e}"
                ))
            })?;
        let sums = String::from_utf8_lossy(&sums);
        let expected = release::expected_sum(&sums, &file).map_err(fail)?.ok_or_else(|| {
            fail(format!(
                "Für diesen Rechner gibt es noch keine Version. Im Release v{version} von {repo} fehlt eine Datei mit Prüfsumme für {} {arch} (gesucht: {file}).",
                os.release_name()
            ))
        })?;

        let icm_dir = env.home().join(".icm");
        std::fs::create_dir_all(&icm_dir).map_err(|e| fail(e.to_string()))?;
        clear_stale_staging(&icm_dir, STALE_STAGING_AGE);
        let staging = tempfile::Builder::new()
            .prefix(".w3d-staging-")
            .tempdir_in(&icm_dir)
            .map_err(|e| fail(e.to_string()))?;
        let archive = staging.path().join(&file);
        let response =
            release::fetch(http, &release::download_url(repo, version, &file)).map_err(fail)?;
        let actual = release::download_to(response, &archive).map_err(fail)?;
        if actual != expected {
            return Err(fail(format!("Die Prüfsumme von {file} stimmt nicht.")));
        }
        let program = tool.file_name(os);
        let unpacked = staging.path().join(&program);
        release::extract(&archive, kind, &program, &unpacked).map_err(fail)?;

        let bin = bin_dir(env);
        std::fs::create_dir_all(&bin).map_err(|e| fail(e.to_string()))?;
        let dest = bin.join(&program);
        place(&unpacked, &dest, os).map_err(fail)?;
        Ok(dest)
    }

    /// Runs `configure` and keeps a failure as a hint for the status.
    fn note_configure(&self, icm: &std::path::Path, tool: &Tool, program: &std::path::Path) {
        let mut cache = Cache::load(self.env.as_ref());
        let key = configure_key(icm, &tool.id);
        match self.configure(tool, program) {
            Ok(()) => cache.configure.remove(&key),
            Err(message) => cache.configure.insert(key, message),
        };
        let _ = cache.save(self.env.as_ref());
    }

    /// `configure` in the order of the manifest, each as
    /// `config set <key> <value>` with the value as one argument. The first that
    /// fails stops the rest; its sentence becomes a hint.
    fn configure(&self, tool: &Tool, program: &std::path::Path) -> Result<(), String> {
        if !crate::status::runs_from_our_folders(self.env.as_ref(), program) {
            return Err(format!(
                "{} liegt nicht in ~/.icm/bin, die Einrichtung läuft nicht.",
                program.display()
            ));
        }
        for (key, value) in &tool.configure {
            let output = self.runner.run(&Command {
                program: program.to_path_buf(),
                args: crate::manifest::config_set_value(key, value),
                stdin: None,
                stream: false,
                on_line: None,
                timeout: self.command_timeout,
                cancel: None,
                env: Vec::new(),
            });
            let problem = match output {
                Ok(o) if o.success() => continue,
                Ok(o) => first_line(&o.stderr)
                    .or_else(|| first_line(&o.stdout))
                    .unwrap_or_else(|| format!("Exit {:?}", o.code)),
                Err(e) => e,
            };
            return Err(format!(
                "Die Einrichtung «config set {key}» ist gescheitert: {problem}"
            ));
        }
        Ok(())
    }
}

/// Renames the unpacked program over `dest`. On Windows a running program
/// cannot be replaced, but renamed: the old one goes to `<program>.old` first
/// and comes back when the new one cannot take its place.
fn place(unpacked: &std::path::Path, dest: &std::path::Path, os: Os) -> Result<(), String> {
    let mut moved_old = None;
    if os == Os::Windows && dest.exists() {
        let mut old = dest.as_os_str().to_owned();
        old.push(".old");
        let old = PathBuf::from(old);
        let _ = std::fs::remove_file(&old);
        std::fs::rename(dest, &old).map_err(|e| e.to_string())?;
        moved_old = Some(old);
    }
    if let Err(e) = std::fs::rename(unpacked, dest) {
        if let Some(old) = moved_old {
            if let Err(back) = std::fs::rename(&old, dest) {
                return Err(format!(
                    "{e}. Das alte Programm liegt noch in {}: {back}",
                    old.display()
                ));
            }
        }
        return Err(e.to_string());
    }
    Ok(())
}

/// How old a `.w3d-staging-*` folder must be before an install clears it.
/// A younger one may belong to an install running in parallel.
const STALE_STAGING_AGE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Removes `.w3d-staging-*` folders an earlier run left behind (a crash or a
/// killed process): only those last changed more than `max_age` ago, so the
/// folder of an install running in parallel stays.
fn clear_stale_staging(icm_dir: &std::path::Path, max_age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(icm_dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with(".w3d-staging-")
        {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|changed| now.duration_since(changed).ok())
            .is_some_and(|age| age > max_age);
        if old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Hints a report adds for the person: the path change and a failed configure.
pub fn report_hints(report: &Report) -> Vec<Hint> {
    let mut hints: Vec<Hint> = report
        .status
        .hints
        .iter()
        .filter(|h| h.code == "configure_failed")
        .cloned()
        .collect();
    if let Some(message) = report.path.as_ref().and_then(PathChange::message) {
        hints.push(Hint::new("path", message));
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    fn open_folder(folder: &std::path::Path) -> std::fs::File {
        std::fs::File::open(folder).unwrap()
    }

    /// Windows opens a folder only with FILE_FLAG_BACKUP_SEMANTICS, here with
    /// FILE_WRITE_ATTRIBUTES alone.
    #[cfg(windows)]
    fn open_folder(folder: &std::path::Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .access_mode(0x100)
            .custom_flags(0x0200_0000)
            .open(folder)
            .unwrap()
    }

    #[test]
    fn only_staging_folders_older_than_the_limit_are_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let fresh = dir.path().join(".w3d-staging-running");
        let stale = dir.path().join(".w3d-staging-crashed");
        let other = dir.path().join("bin");
        for folder in [&fresh, &stale, &other] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let two_hours_ago =
            std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 60 * 60);
        for folder in [&stale, &other] {
            open_folder(folder).set_modified(two_hours_ago).unwrap();
        }
        clear_stale_staging(dir.path(), STALE_STAGING_AGE);
        assert!(fresh.exists(), "the folder of a parallel install stays");
        assert!(!stale.exists());
        assert!(other.exists(), "only our own folders go");
    }

    #[test]
    fn on_windows_the_old_program_comes_back_when_the_new_one_cannot_take_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("m365.exe");
        std::fs::write(&dest, "old").unwrap();
        // The unpacked program is gone, so the second rename fails.
        let missing = dir.path().join("staging").join("m365.exe");
        assert!(place(&missing, &dest, Os::Windows).is_err());
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "old");
        assert!(!dir.path().join("m365.exe.old").exists());
    }

    #[test]
    fn on_windows_the_new_program_takes_the_place_and_the_old_one_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("m365.exe");
        std::fs::write(&dest, "old").unwrap();
        let unpacked = dir.path().join("new");
        std::fs::write(&unpacked, "new").unwrap();
        place(&unpacked, &dest, Os::Windows).unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "new");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("m365.exe.old")).unwrap(),
            "old"
        );
    }
}
