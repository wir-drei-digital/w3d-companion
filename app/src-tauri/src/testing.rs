//! Fakes of the ports for the tests of the app: a temporary home, no network,
//! a runner that plays one of our CLIs, an in-memory keychain.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use w3d_core::ports::{
    Command, Env, Http, HttpRequest, HttpResponse, Os, Output, Runner, Secret, Secrets,
};
use w3d_core::App;

pub struct TestEnv {
    pub home: PathBuf,
    pub os: Os,
}

impl Env for TestEnv {
    fn home(&self) -> PathBuf {
        self.home.clone()
    }
    fn config_dir(&self) -> PathBuf {
        self.home.join("config")
    }
    fn os(&self) -> Os {
        self.os
    }
    fn arch(&self) -> String {
        "arm64".into()
    }
    fn path(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn now(&self) -> u64 {
        1_800_000_000
    }
    fn shell_profile(&self) -> Option<PathBuf> {
        Some(self.home.join(".zprofile"))
    }
    fn user_path(&self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    fn set_user_path(&self, _entries: &[String]) -> Result<(), String> {
        Ok(())
    }
    /// No variable: the tests of the app run as on a laptop.
    fn var(&self, _name: &str) -> Option<String> {
        None
    }
    fn dir_exists(&self, _path: &Path) -> bool {
        false
    }
    fn current_dir(&self) -> Option<PathBuf> {
        None
    }
}

/// One start of a program, as the runner saw it.
#[derive(Debug, Clone)]
pub struct Run {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub stdin: Option<String>,
}

#[derive(Clone, Default)]
pub struct Fakes {
    runs: Arc<Mutex<Vec<Run>>>,
    http_calls: Arc<Mutex<usize>>,
    signed_in: Arc<Mutex<bool>>,
    keychain: Arc<Mutex<HashMap<(String, String), Secret>>>,
}

impl Fakes {
    pub fn runs(&self) -> Vec<Run> {
        self.runs.lock().unwrap().clone()
    }
    pub fn http_calls(&self) -> usize {
        *self.http_calls.lock().unwrap()
    }
}

/// No network at all.
impl Http for Fakes {
    fn send(&self, _request: &HttpRequest) -> Result<HttpResponse, String> {
        *self.http_calls.lock().unwrap() += 1;
        Err("kein Netz im Test".into())
    }
}

/// Plays one of our CLIs: `version`, `auth status|logout`, `config set <key>`
/// with the key on standard input (echoed back, so the core has to black it
/// out) and `config set <key> <value>` for a setting.
impl Runner for Fakes {
    fn run(&self, command: &Command) -> Result<Output, String> {
        self.runs.lock().unwrap().push(Run {
            program: command.program.clone(),
            args: command.args.clone(),
            stdin: command.stdin.as_ref().map(|s| s.expose().to_string()),
        });
        let name = command
            .program
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let args: Vec<&str> = command.args.iter().map(String::as_str).collect();
        let ok = |stdout: String| {
            Ok(Output {
                code: Some(0),
                stdout,
                stderr: String::new(),
            })
        };
        match args.as_slice() {
            ["version"] => ok(format!("{name} 0.1.0\n")),
            ["auth", "status"] => ok(if *self.signed_in.lock().unwrap() {
                "{\"mode\":\"pat\",\"missing\":[]}\n".into()
            } else {
                "{\"mode\":\"none\"}\n".into()
            }),
            ["auth", "logout"] => {
                *self.signed_in.lock().unwrap() = false;
                ok("abgemeldet\n".into())
            }
            ["config", "set", _, _] => ok("gesetzt\n".into()),
            ["config", "set", _] => {
                *self.signed_in.lock().unwrap() = true;
                let echoed = command
                    .stdin
                    .as_ref()
                    .map(|s| s.expose().to_string())
                    .unwrap_or_default();
                ok(format!("gespeichert: {echoed}\n"))
            }
            _ => Ok(Output {
                code: Some(2),
                stdout: String::new(),
                stderr: "unbekannter Befehl".into(),
            }),
        }
    }
}

impl Secrets for Fakes {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, String> {
        Ok(self
            .keychain
            .lock()
            .unwrap()
            .get(&(service.into(), account.into()))
            .cloned())
    }
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), String> {
        self.keychain
            .lock()
            .unwrap()
            .insert((service.into(), account.into()), value.clone());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        self.keychain
            .lock()
            .unwrap()
            .remove(&(service.into(), account.into()));
        Ok(())
    }
}

pub struct World {
    pub dir: tempfile::TempDir,
    pub fakes: Fakes,
}

impl World {
    pub fn new() -> World {
        World {
            dir: tempfile::tempdir().unwrap(),
            fakes: Fakes::default(),
        }
    }

    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    pub fn env(&self) -> TestEnv {
        TestEnv {
            home: self.home(),
            os: Os::Mac,
        }
    }

    pub fn app(&self) -> App {
        App::new(
            Box::new(self.env()),
            Box::new(self.fakes.clone()),
            Box::new(self.fakes.clone()),
            Box::new(self.fakes.clone()),
        )
    }

    pub fn dir(&self, name: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    /// A folder with this manifest.
    pub fn icm(&self, manifest: &str) -> PathBuf {
        let folder = self.dir("icm");
        std::fs::write(folder.join("icm.toml"), manifest).unwrap();
        folder
    }

    /// A program file in `~/.icm/bin`; the fake runner answers for it.
    pub fn installed(&self, bin: &str) -> PathBuf {
        let path = self.home().join(".icm").join("bin").join(bin);
        write(&path, b"#!/bin/sh\n");
        path
    }
}

pub fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}
