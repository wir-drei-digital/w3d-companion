//! What the tool remembers: the ICMs, the chosen one, the address of the cloud.
//! Never a secret.
use crate::ports::Env;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IcmRef {
    pub path: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CloudRef {
    pub origin: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub icms: Vec<IcmRef>,
    #[serde(default)]
    pub current: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud: Option<CloudRef>,
    /// Set by `load` when the file was broken and went aside: the sentence
    /// for the person. Never written.
    #[serde(skip)]
    pub broken: Option<String>,
}

pub fn dir(env: &dyn Env) -> PathBuf {
    env.config_dir().join("w3d")
}

/// Without a home the folder of `w3d` would hang on the folder a call happens to
/// stand in: `Err` is the sentence for the person.
pub(crate) fn check_dir(path: &Path) -> Result<(), String> {
    if path.is_absolute() {
        return Ok(());
    }
    Err(format!(
        "w3d findet den Ordner für deine Einstellungen nicht, «{}» ist kein vollständiger Pfad. Setz HOME auf deinen persönlichen Ordner und versuche es noch einmal.",
        path.display()
    ))
}

/// Creates the folder of `w3d` and what is missing above it, never a relative
/// one (`check_dir`). On unix only this user gets into a folder made here; one
/// that exists stays as it is.
pub(crate) fn create_dir(path: &Path) -> std::io::Result<()> {
    check_dir(path).map_err(std::io::Error::other)?;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

fn config_file(env: &dyn Env) -> PathBuf {
    dir(env).join("config.json")
}

fn cache_file(env: &dyn Env) -> PathBuf {
    dir(env).join("cache.json")
}

impl Config {
    /// A missing file is an empty config. A broken one is renamed to
    /// `config.json.broken`, so the next save does not wipe it, and `broken`
    /// says so.
    pub fn load(env: &dyn Env) -> Config {
        // What lies in a relative folder is not from `w3d`: it writes none there.
        if let Err(sentence) = check_dir(&dir(env)) {
            return Config {
                broken: Some(sentence),
                ..Config::default()
            };
        }
        let file = config_file(env);
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Config::default(),
            Err(e) => {
                return Config {
                    broken: Some(format!(
                        "Die Konfiguration {} ist nicht lesbar: {e}",
                        file.display()
                    )),
                    ..Config::default()
                }
            }
        };
        match serde_json::from_str(&text) {
            Ok(config) => config,
            Err(_) => {
                let aside = file.with_extension("json.broken");
                let broken = match std::fs::rename(&file, &aside) {
                    Ok(()) => format!(
                        "Die Konfiguration war beschädigt. Sie liegt jetzt als {} daneben, w3d hat neu begonnen. Wähle deinen Workspace wieder.",
                        aside.display()
                    ),
                    Err(e) => format!(
                        "Die Konfiguration {} ist beschädigt und liess sich nicht beiseitelegen: {e}",
                        file.display()
                    ),
                };
                Config {
                    broken: Some(broken),
                    ..Config::default()
                }
            }
        }
    }

    pub fn save(&self, env: &dyn Env) -> std::io::Result<()> {
        write_json(&config_file(env), self)
    }

    pub fn current_icm(&self) -> Option<&Path> {
        self.current
            .and_then(|i| self.icms.get(i))
            .map(|r| r.path.as_path())
    }

    pub fn choose(&mut self, path: PathBuf) {
        let index = match self.icms.iter().position(|r| r.path == path) {
            Some(i) => i,
            None => {
                self.icms.push(IcmRef { path });
                self.icms.len() - 1
            }
        };
        self.current = Some(index);
    }
}

/// The newest release per repository, as last seen.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Latest {
    pub version: String,
    pub checked_at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Cache {
    #[serde(default)]
    pub latest: BTreeMap<String, Latest>,
    /// `configure_key` (ICM and tool) to the sentence of a `configure` command
    /// that failed after the last install. Cleared by the next install whose
    /// commands all pass.
    #[serde(default)]
    pub configure: BTreeMap<String, String>,
}

/// The key of a failed `configure` in the cache: per ICM, since two ICMs may
/// set up the same tool differently.
pub fn configure_key(icm: &Path, tool: &str) -> String {
    format!("{}#{tool}", icm.display())
}

impl Cache {
    pub fn load(env: &dyn Env) -> Cache {
        read_json(&cache_file(env)).unwrap_or_default()
    }

    pub fn save(&self, env: &dyn Env) -> std::io::Result<()> {
        write_json(&cache_file(env), self)
    }
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        create_dir(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(tmp, path)
}
