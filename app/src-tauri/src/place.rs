//! On start the app puts the `w3d` it carries into `<home>/.icm/bin`, so an
//! agent in the terminal finds the same program as the window, and makes sure
//! that folder is in the path of the person. A copy that is already the same
//! stays untouched, and a newer `w3d` there is never replaced by an older one.
use serde::Serialize;
use std::path::{Path, PathBuf};
use w3d_core::path::{self, PathChange};
use w3d_core::ports::{Command, Env, Os, Runner};
use w3d_core::status::{bin_dir, parse_version, PROBE_TIMEOUT};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Placed {
    /// `w3d` was copied; `path` says what happened to the path of the person.
    Copied {
        to: PathBuf,
        path: PathChange,
    },
    /// The same program already lies there. The path is still made sure of,
    /// in case the line in the profile went missing.
    AlreadyThere {
        to: PathBuf,
        path: PathChange,
    },
    /// A newer `w3d` already lies there (from a newer app or installed by
    /// hand); it stays. The path is still made sure of.
    KeptNewer {
        to: PathBuf,
        version: String,
        own: String,
        path: PathChange,
    },
    /// The app carries no usable `w3d` (a build without `npm run sidecar`).
    NoSource {
        reason: String,
    },
    Failed {
        reason: String,
    },
}

impl Placed {
    /// One sentence for the person, when there is something to say.
    pub fn message(&self) -> Option<String> {
        match self {
            Placed::Copied { to, path } => {
                let mut text = format!(
                    "Das Programm w3d liegt jetzt in {}, damit auch ein Agent im Terminal es findet.",
                    to.display()
                );
                if let Some(more) = path.message() {
                    text.push(' ');
                    text.push_str(&more);
                }
                Some(text)
            }
            // Only a real change is said: a line added again, or a failure.
            Placed::AlreadyThere { path, .. } => path.message(),
            Placed::KeptNewer {
                to,
                version,
                own,
                path,
            } => {
                let mut text = format!(
                    "In {} liegt schon w3d {version}, neuer als die {own} dieser App. Es bleibt, wie es ist.",
                    to.display()
                );
                if let Some(more) = path.message() {
                    text.push(' ');
                    text.push_str(&more);
                }
                Some(text)
            }
            Placed::NoSource { reason } | Placed::Failed { reason } => Some(format!(
                "Das Programm w3d liess sich nicht nach ~/.icm/bin legen: {reason}"
            )),
        }
    }
}

/// The program the app carries: `w3d-cli` next to its own executable (named
/// so in the bundle, see `build.rs`).
pub fn bundled(exe: &Path, os: Os) -> PathBuf {
    let dir = exe.parent().unwrap_or(Path::new("."));
    dir.join(if os == Os::Windows {
        "w3d-cli.exe"
    } else {
        "w3d-cli"
    })
}

fn file_name(os: Os) -> &'static str {
    if os == Os::Windows {
        "w3d.exe"
    } else {
        "w3d"
    }
}

/// Where `place_cli` puts `w3d`. A clone from the cloud asks the program there
/// for its token: the window itself is no command.
pub fn placed_at(env: &dyn Env) -> PathBuf {
    bin_dir(env).join(file_name(env.os()))
}

/// The version of the `w3d` at `program`, from `w3d --version`. `None` when it
/// does not say one (then it is taken as older and replaced).
fn version_of(runner: &dyn Runner, program: &Path) -> Option<semver::Version> {
    let output = runner
        .run(&Command {
            program: program.to_path_buf(),
            args: vec!["--version".into()],
            stdin: None,
            stream: false,
            on_line: None,
            timeout: PROBE_TIMEOUT,
            cancel: None,
            env: Vec::new(),
        })
        .ok()?;
    output
        .success()
        .then(|| parse_version(&output.stdout))
        .flatten()
}

/// Puts the `w3d` at `source` (version `own`) into `~/.icm/bin`, unless the
/// same or a newer one already lies there.
pub fn place_cli(env: &dyn Env, runner: &dyn Runner, source: &Path, own: &str) -> Placed {
    let bytes = match std::fs::read(source) {
        Ok(bytes) if !bytes.is_empty() => bytes,
        Ok(_) => {
            return Placed::NoSource {
                reason: format!("{} ist leer.", source.display()),
            }
        }
        Err(e) => {
            return Placed::NoSource {
                reason: format!("{} ist nicht lesbar: {e}", source.display()),
            }
        }
    };
    let dir = bin_dir(env);
    let to = placed_at(env);
    if std::fs::read(&to).is_ok_and(|old| old == bytes) {
        return Placed::AlreadyThere {
            to,
            path: path::ensure(env),
        };
    }
    if to.is_file() {
        if let (Some(there), Ok(own_version)) =
            (version_of(runner, &to), semver::Version::parse(own))
        {
            if there > own_version {
                return Placed::KeptNewer {
                    to,
                    version: there.to_string(),
                    own: own.to_string(),
                    path: path::ensure(env),
                };
            }
        }
    }
    if let Err(e) = write_beside(&dir, &to, &bytes) {
        return Placed::Failed {
            reason: format!("{} ist nicht schreibbar: {e}", dir.display()),
        };
    }
    Placed::Copied {
        to,
        path: path::ensure(env),
    }
}

/// Writes next to the target and renames, so a half-written program never
/// takes the place of a working one.
fn write_beside(dir: &Path, to: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(".w3d-app-copy");
    std::fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&tmp, to).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{write, World};

    #[test]
    fn the_first_start_copies_w3d_and_puts_the_folder_in_the_path() {
        let world = World::new();
        let source = world.dir("app").join("w3d");
        write(&source, b"program v1");
        let placed = place_cli(&world.env(), &world.fakes, &source, "0.1.0");
        let to = world.home().join(".icm").join("bin").join("w3d");
        assert_eq!(
            placed,
            Placed::Copied {
                to: to.clone(),
                path: PathChange::AddedToProfile {
                    file: world.home().join(".zprofile")
                }
            }
        );
        assert_eq!(std::fs::read(&to).unwrap(), b"program v1");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&to).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "executable");
        }
        let message = placed.message().unwrap();
        assert!(message.contains(".icm/bin"), "{message}");
        assert!(!world.home().join(".icm/bin/.w3d-app-copy").exists());
    }

    #[test]
    fn the_same_program_stays_untouched_and_nothing_is_said() {
        let world = World::new();
        let source = world.dir("app").join("w3d");
        write(&source, b"program v1");
        place_cli(&world.env(), &world.fakes, &source, "0.1.0");
        let profile = std::fs::read_to_string(world.home().join(".zprofile")).unwrap();
        let placed = place_cli(&world.env(), &world.fakes, &source, "0.1.0");
        assert!(matches!(
            placed,
            Placed::AlreadyThere {
                path: PathChange::AlreadyInProfile { .. },
                ..
            }
        ));
        assert_eq!(placed.message(), None);
        assert_eq!(
            std::fs::read_to_string(world.home().join(".zprofile")).unwrap(),
            profile,
            "nothing added twice"
        );
    }

    #[test]
    fn a_newer_app_replaces_the_copy() {
        let world = World::new();
        let source = world.dir("app").join("w3d");
        write(&source, b"program v1");
        place_cli(&world.env(), &world.fakes, &source, "0.1.0");
        write(&source, b"program v2");
        assert!(matches!(
            place_cli(&world.env(), &world.fakes, &source, "0.1.0"),
            Placed::Copied { .. }
        ));
        assert_eq!(
            std::fs::read(world.home().join(".icm/bin/w3d")).unwrap(),
            b"program v2"
        );
    }

    #[test]
    fn an_empty_stand_in_is_never_copied() {
        let world = World::new();
        let source = world.dir("app").join("w3d");
        write(&source, b"");
        let placed = place_cli(&world.env(), &world.fakes, &source, "0.1.0");
        assert!(matches!(placed, Placed::NoSource { .. }));
        assert!(placed.message().is_some());
        assert!(!world.home().join(".icm").exists());
        let missing = place_cli(
            &world.env(),
            &world.fakes,
            &world.dir("app").join("nope"),
            "0.1.0",
        );
        assert!(matches!(missing, Placed::NoSource { .. }));
    }

    #[test]
    fn on_windows_the_program_is_w3d_exe() {
        let world = World::new();
        let exe = world.dir("app").join("w3d-companion.exe");
        assert_eq!(
            bundled(&exe, Os::Windows),
            world.dir("app").join("w3d-cli.exe")
        );
        assert_eq!(
            bundled(&world.dir("app").join("w3d-companion"), Os::Mac),
            world.dir("app").join("w3d-cli")
        );
        let source = world.dir("app").join("w3d.exe");
        write(&source, b"program");
        let mut env = world.env();
        env.os = Os::Windows;
        let placed = place_cli(&env, &world.fakes, &source, "0.1.0");
        let Placed::Copied { to, .. } = placed else {
            panic!("copied")
        };
        assert_eq!(to, world.home().join(".icm").join("bin").join("w3d.exe"));
        assert_eq!(placed_at(&env), to);
    }

    #[test]
    fn an_unchanged_copy_still_puts_the_folder_back_in_the_path() {
        let world = World::new();
        let source = world.dir("app").join("w3d");
        write(&source, b"program v1");
        place_cli(&world.env(), &world.fakes, &source, "0.1.0");
        std::fs::remove_file(world.home().join(".zprofile")).unwrap();
        let placed = place_cli(&world.env(), &world.fakes, &source, "0.1.0");
        assert!(matches!(
            placed,
            Placed::AlreadyThere {
                path: PathChange::AddedToProfile { .. },
                ..
            }
        ));
        assert!(placed.message().unwrap().contains(".icm/bin"));
        assert!(std::fs::read_to_string(world.home().join(".zprofile"))
            .unwrap()
            .contains(".icm/bin"));
    }

    #[test]
    fn an_older_w3d_in_the_old_folder_stays_untouched() {
        let world = World::new();
        let old_dir = world.home().join("Library/Application Support/icm");
        let old = old_dir.join("w3d");
        write(&old, b"older program");
        let source = world.dir("app").join("w3d");
        write(&source, b"program v2");
        assert!(matches!(
            place_cli(&world.env(), &world.fakes, &source, "0.1.0"),
            Placed::Copied { .. }
        ));
        assert!(matches!(
            place_cli(&world.env(), &world.fakes, &source, "0.1.0"),
            Placed::AlreadyThere { .. }
        ));
        assert_eq!(std::fs::read(&old).unwrap(), b"older program");
        assert_eq!(std::fs::read_dir(&old_dir).unwrap().count(), 1);
    }

    /// Answers `--version` of a `w3d` with this version.
    struct Says(&'static str);

    impl Runner for Says {
        fn run(&self, _command: &Command) -> Result<w3d_core::ports::Output, String> {
            Ok(w3d_core::ports::Output {
                code: Some(0),
                stdout: format!("w3d {}\n", self.0),
                stderr: String::new(),
            })
        }
    }

    #[test]
    fn a_newer_w3d_in_the_folder_is_never_replaced_by_an_older_app() {
        let world = World::new();
        let to = world.home().join(".icm/bin/w3d");
        write(&to, b"program v9");
        let source = world.dir("app").join("w3d");
        write(&source, b"program v1");
        let placed = place_cli(&world.env(), &Says("0.9.0"), &source, "0.1.0");
        assert!(
            matches!(&placed, Placed::KeptNewer { version, .. } if version == "0.9.0"),
            "{placed:?}"
        );
        assert_eq!(std::fs::read(&to).unwrap(), b"program v9");
        let message = placed.message().unwrap();
        assert!(
            message.contains("0.9.0") && message.contains("0.1.0"),
            "{message}"
        );
    }

    #[test]
    fn an_older_or_unreadable_w3d_in_the_folder_is_replaced() {
        let world = World::new();
        let to = world.home().join(".icm/bin/w3d");
        write(&to, b"program v0");
        let source = world.dir("app").join("w3d");
        write(&source, b"program v1");
        assert!(matches!(
            place_cli(&world.env(), &Says("0.0.9"), &source, "0.1.0"),
            Placed::Copied { .. }
        ));
        assert_eq!(std::fs::read(&to).unwrap(), b"program v1");
        write(&to, b"something else");
        assert!(matches!(
            place_cli(&world.env(), &world.fakes, &source, "0.1.0"),
            Placed::Copied { .. }
        ));
    }
}
