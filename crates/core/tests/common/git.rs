//! The real git of this machine, kept away from its settings: no inherited
//! variable, home and global config in the folder of the test, no config of
//! the system.
#![allow(dead_code)]
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::{Arc, Mutex};
use w3d_core::ports::{Command, Env, Output as Ran, Runner};
use w3d_core::real::RealEnv;

#[derive(Clone)]
pub struct Git {
    pub program: PathBuf,
    pub home: PathBuf,
    /// Variables on top of the fixed ones (a proxy, a certificate).
    pub vars: Vec<(String, String)>,
    /// Everything git printed so far.
    pub said: Arc<Mutex<Vec<u8>>>,
}

impl Git {
    /// A git with its home in `dir/git home`.
    pub fn new(dir: &Path) -> Git {
        let home = dir.join("git home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("gitconfig"), "").unwrap();
        Git {
            program: w3d_core::fetch::find_git(&RealEnv).expect("the tests need git"),
            home,
            vars: Vec::new(),
            said: Arc::default(),
        }
    }

    pub fn global_config(&self) -> PathBuf {
        self.home.join("gitconfig")
    }

    pub fn command(&self) -> std::process::Command {
        let mut command = std::process::Command::new(&self.program);
        command
            .env_clear()
            .env("PATH", known_path())
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.global_config())
            .env("GIT_TERMINAL_PROMPT", "0")
            .envs(self.vars.iter().map(|(k, v)| (k, v)));
        command
    }

    /// Runs git in `folder` with this on its standard input.
    pub fn feed(&self, folder: &Path, args: &[&str], input: &str) -> Output {
        use std::io::Write;
        let mut child = self
            .command()
            .current_dir(folder)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        self.heard(child.wait_with_output().unwrap())
    }

    fn heard(&self, out: Output) -> Output {
        let mut said = self.said.lock().unwrap();
        said.extend(&out.stdout);
        said.extend(&out.stderr);
        out
    }

    pub fn run(&self, folder: &Path, args: &[&str]) -> Output {
        self.feed(folder, args, "")
    }

    /// Runs git, which has to succeed; its standard output.
    pub fn ok(&self, folder: &Path, args: &[&str]) -> String {
        let out = self.run(folder, args);
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    /// A bare repo at `path` with one commit that holds an `icm.toml`.
    pub fn icm_repo(&self, path: &Path) {
        let work = path.with_extension("work");
        std::fs::create_dir_all(&work).unwrap();
        self.ok(&work, &["init", "-q", "-b", "main"]);
        std::fs::write(
            work.join("icm.toml"),
            "schema = 1\n[icm]\nname = \"Muster Bau\"\n",
        )
        .unwrap();
        self.ok(&work, &["add", "icm.toml"]);
        self.commit(&work, "Anfang");
        let (work, bare) = (work.to_str().unwrap(), path.to_str().unwrap());
        self.ok(Path::new(work), &["clone", "-q", "--bare", work, bare]);
    }

    /// Commits as someone else than the person of the clone.
    pub fn commit(&self, folder: &Path, message: &str) {
        self.ok(
            folder,
            &[
                "-c",
                "user.name=Server",
                "-c",
                "user.email=server@example.com",
                "commit",
                "-q",
                "-m",
                message,
            ],
        );
    }
}

/// The folders of the system only, for the sh git starts.
fn known_path() -> std::ffi::OsString {
    let dirs = RealEnv.known_program_dirs();
    std::env::join_paths(dirs.into_iter().chain(["/bin".into()])).unwrap()
}

/// The app starts the real git, kept away in the same way.
impl Runner for Git {
    fn run(&self, command: &Command) -> Result<Ran, String> {
        let out = self
            .command()
            .args(&command.args)
            .envs(command.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .output()
            .map(|out| self.heard(out))
            .map_err(|e| e.to_string())?;
        Ok(Ran {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }
}
