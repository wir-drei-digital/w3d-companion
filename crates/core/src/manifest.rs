//! The manifest `icm.toml`: which CLIs belong to an ICM. Read generously: an
//! unknown field is a hint, a broken tool is listed with its reason, and only a
//! file that is unreadable as a whole or a newer `schema` is refused. An ICM
//! without the file is an ICM without tools.
use crate::frame::one_line;
use crate::ports::printable;
use crate::Error;
use semver::Version;
use serde::Serialize;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use toml::{Table, Value};

/// The newest manifest schema this build understands.
pub const SCHEMA: i64 = 1;

pub const FILE: &str = "icm.toml";

/// The file with the version of the ICM, at its root.
pub const VERSION_FILE: &str = "VERSION";

/// The most characters a version from that file may have, and how much of the
/// file is read to find it.
const MAX_VERSION: usize = 64;
const VERSION_PIECE: u64 = 1024;

/// The one sentence for an ICM without a manifest: no error, also for the
/// person who picked another folder than they meant.
pub const NO_MANIFEST: &str =
    "Dieser Workspace nennt keine Werkzeuge: Im Ordner liegt keine icm.toml.";

/// The only GitHub owner a `github-release` may come from. A manifest is
/// untrusted input, so w3d fetches and starts only programs of this owner.
pub const TRUSTED_OWNER: &str = "wir-drei-digital";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hint {
    pub code: String,
    pub message: String,
}

impl Hint {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Hint {
            code: code.into(),
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    GithubRelease {
        repo: String,
        /// The name in the release files; defaults to `bin`.
        project: Option<String>,
    },
    Icm,
}

/// The commands of a sign-in. They are fixed in the core: a manifest names
/// keys and values, never arguments of a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commands {
    pub status: Vec<String>,
    pub login: Vec<String>,
    pub logout: Vec<String>,
}

impl Commands {
    pub fn fixed(browser: bool) -> Self {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Commands {
            status: args(&["auth", "status"]),
            login: if browser {
                args(&["auth", "login"])
            } else {
                Vec::new()
            },
            logout: args(&["auth", "logout"]),
        }
    }
}

/// `config set <key>`: the sign-in key goes on standard input, never as an
/// argument.
pub fn config_set(key: &str) -> Vec<String> {
    vec!["config".into(), "set".into(), key.into()]
}

/// `config set <key> <value>` for a setting without a secret: the value is
/// one argument of its own, never passed through a shell.
pub fn config_set_value(key: &str, value: &str) -> Vec<String> {
    vec!["config".into(), "set".into(), key.into(), value.into()]
}

/// A setting value that may go on a command line: not starting with `-`,
/// one line of at most [`MAX_VALUE`] characters, no control character and
/// no line or paragraph separator.
pub fn config_value_ok(value: &str) -> bool {
    !value.starts_with('-')
        && value.chars().count() <= MAX_VALUE
        && !value
            .chars()
            .any(|c| c.is_control() || c == '\u{2028}' || c == '\u{2029}')
}

/// The longest value `configure` takes.
pub const MAX_VALUE: usize = 2048;

/// A config key: `^[a-z0-9][a-z0-9._-]{0,63}$`. Nothing else ever reaches a
/// command line from a manifest.
pub fn config_key_ok(key: &str) -> bool {
    let bytes = key.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes.iter().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

fn config_key(key: &str, place: &str) -> Result<String, String> {
    if config_key_ok(key) {
        Ok(key.to_string())
    } else {
        Err(format!(
            "{place} «{key}» ist kein Name einer Einstellung. Erlaubt sind Kleinbuchstaben, Ziffern, Punkt, Unterstrich und Bindestrich, bis 64 Zeichen."
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    Browser(Commands),
    Key {
        commands: Commands,
        /// The label of the field for the key.
        field: String,
        /// `config set <auth.key>`, built by the core; the key goes on
        /// standard input.
        set: Vec<String>,
    },
    None,
}

impl Auth {
    pub fn commands(&self) -> Option<&Commands> {
        match self {
            Auth::Browser(c) => Some(c),
            Auth::Key { commands, .. } => Some(commands),
            Auth::None => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub id: String,
    pub title: String,
    pub description: String,
    pub bin: String,
    pub version: Option<Version>,
    pub source: Source,
    pub auth: Auth,
    /// Keys and values, in the order of the manifest; each runs as
    /// `config set <key> <value>`, the value as one argument.
    pub configure: Vec<(String, String)>,
    pub hints: Vec<Hint>,
}

impl Tool {
    /// The file name of the program on this system.
    pub fn file_name(&self, os: crate::ports::Os) -> String {
        if os == crate::ports::Os::Windows {
            format!("{}.exe", self.bin)
        } else {
            self.bin.clone()
        }
    }

    pub fn project(&self) -> Option<&str> {
        match &self.source {
            Source::GithubRelease { project, .. } => Some(project.as_deref().unwrap_or(&self.bin)),
            Source::Icm => None,
        }
    }
}

/// A tool whose entry could not be read. The others stay usable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadTool {
    pub id: String,
    pub title: String,
    pub description: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Tool(Box<Tool>),
    Bad(BadTool),
}

impl Entry {
    pub fn id(&self) -> &str {
        match self {
            Entry::Tool(t) => &t.id,
            Entry::Bad(b) => &b.id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: Option<String>,
    pub tools: Vec<Entry>,
    pub hints: Vec<Hint>,
}

impl Manifest {
    /// What counts for the ICM in `folder` when it has no manifest: the name of
    /// the folder, without anything that steers a terminal, and no tools.
    pub fn absent(folder: &Path) -> Manifest {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        let name = one_line(&printable(&name)).trim().to_string();
        Manifest {
            name: if name.is_empty() {
                "Workspace".into()
            } else {
                name
            },
            version: None,
            tools: Vec::new(),
            hints: vec![Hint::new("no_manifest", NO_MANIFEST)],
        }
    }
}

/// Where the manifest of a folder lies: `<folder>/icm.toml`, then
/// `<folder>/_system/icm.toml`. `None` only when nothing of that name lies in
/// either place; something there that is no readable file is an error, so a
/// broken ICM never passes for one without tools.
pub fn find(folder: &Path) -> Result<Option<PathBuf>, Error> {
    if let Some(path) = there(folder.join(FILE))? {
        return Ok(Some(path));
    }
    let system = folder.join("_system");
    match std::fs::metadata(&system) {
        Ok(meta) if meta.is_dir() => there(system.join(FILE)),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(unreadable(&system, e)),
    }
}

/// `path`, when a file lies there; `None` when nothing does.
fn there(path: PathBuf) -> Result<Option<PathBuf>, Error> {
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(unreadable(&path, e)),
        Ok(_) => {}
    }
    // Through a link, which may lead nowhere.
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() => Ok(Some(path)),
        Ok(_) => Err(Error::BadManifest(format!(
            "{} ist keine Datei.",
            path.display()
        ))),
        Err(e) => Err(unreadable(&path, e)),
    }
}

fn unreadable(path: &Path, e: std::io::Error) -> Error {
    Error::BadManifest(format!("{} ist nicht lesbar: {e}", path.display()))
}

/// What counts for the ICM in `folder`, whose manifest `find` found at `path`
/// or not at all. When the manifest names no version, the file `VERSION` of
/// the ICM does.
pub fn read(folder: &Path, path: Option<&Path>) -> Result<Manifest, Error> {
    let mut manifest = match path {
        Some(path) => load(path)?,
        None => Manifest::absent(folder),
    };
    if manifest.version.is_none() {
        manifest.version = version_file(folder);
    }
    Ok(manifest)
}

/// The version in `<folder>/VERSION`: its first line, when that is a short
/// plain word. Whatever else lies there means no version and is no error. The
/// file may be a link, but not one that leads out of the ICM.
fn version_file(folder: &Path) -> Option<String> {
    let root = std::fs::canonicalize(folder).ok()?;
    let path = std::fs::canonicalize(root.join(VERSION_FILE)).ok()?;
    // Judged before it is opened: opening a named pipe or a device may hang.
    if !path.starts_with(&root) || !std::fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    // And if something else took its place meanwhile, it still does not hang.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        libc::O_NOFOLLOW | libc::O_NONBLOCK,
    );
    let file = options.open(&path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut piece = Vec::new();
    file.take(VERSION_PIECE).read_to_end(&mut piece).ok()?;
    let line = match piece.iter().position(|&b| b == b'\n') {
        Some(end) => &piece[..end],
        // The line goes on after the piece: nobody knows what it says.
        None if piece.len() as u64 == VERSION_PIECE => return None,
        None => &piece[..],
    };
    let line = line.trim_ascii();
    let plain = |b: &u8| b.is_ascii_alphanumeric() || b".-+_".contains(b);
    if line.is_empty() || line.len() > MAX_VERSION || !line.iter().all(plain) {
        return None;
    }
    String::from_utf8(line.to_vec()).ok()
}

pub fn load(path: &Path) -> Result<Manifest, Error> {
    let text = std::fs::read_to_string(path).map_err(|e| unreadable(path, e))?;
    parse(&text)
}

pub fn parse(text: &str) -> Result<Manifest, Error> {
    let table: Table = text.parse().map_err(|e: toml::de::Error| {
        Error::BadManifest(format!("icm.toml ist kein gültiges TOML: {}", e.message()))
    })?;
    let mut hints = Vec::new();

    match table.get("schema") {
        None => hints.push(Hint::new(
            "no_schema",
            "Das Manifest nennt kein schema, es wird als schema 1 gelesen.",
        )),
        Some(Value::Integer(n)) if *n > SCHEMA => {
            return Err(Error::SchemaTooNew {
                found: *n,
                known: SCHEMA,
            })
        }
        Some(Value::Integer(n)) if *n >= 1 => {}
        Some(other) => {
            return Err(Error::BadManifest(format!(
                "schema muss eine Zahl ab 1 sein, nicht {other}."
            )))
        }
    }

    for key in table.keys() {
        if !matches!(key.as_str(), "schema" | "icm" | "tool") {
            hints.push(unknown("", key));
        }
    }

    let (name, version) = match table.get("icm") {
        Some(Value::Table(icm)) => {
            for key in icm.keys() {
                if !matches!(key.as_str(), "name" | "version") {
                    hints.push(unknown("icm.", key));
                }
            }
            let name = icm.get("name").and_then(Value::as_str).map(str::to_string);
            let version = icm
                .get("version")
                .and_then(Value::as_str)
                .map(str::to_string);
            (name, version)
        }
        Some(_) => {
            hints.push(Hint::new(
                "bad_icm",
                "[icm] ist keine Tabelle und wird übergangen.",
            ));
            (None, None)
        }
        None => (None, None),
    };
    let name = name.unwrap_or_else(|| {
        hints.push(Hint::new(
            "no_name",
            "Das Manifest nennt keinen Namen unter [icm].",
        ));
        "Workspace".to_string()
    });

    let mut tools = Vec::new();
    match table.get("tool") {
        Some(Value::Table(entries)) => {
            for (id, value) in entries {
                tools.push(match tool(id, value) {
                    Ok(tool) => Entry::Tool(Box::new(tool)),
                    Err(reason) => Entry::Bad(BadTool {
                        id: id.clone(),
                        title: str_field(value, "title").unwrap_or_else(|| id.clone()),
                        description: str_field(value, "description").unwrap_or_default(),
                        reason,
                    }),
                });
            }
        }
        Some(_) => hints.push(Hint::new(
            "bad_tools",
            "[tool] ist keine Tabelle, es gibt keine Werkzeuge.",
        )),
        None => hints.push(Hint::new("no_tools", "Das Manifest nennt keine Werkzeuge.")),
    }

    Ok(Manifest {
        name,
        version,
        tools,
        hints,
    })
}

fn unknown(prefix: &str, key: &str) -> Hint {
    Hint::new(
        "unknown_field",
        format!("Das Feld {prefix}{key} ist unbekannt und wird übergangen."),
    )
}

fn str_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

/// A name that is safe as a file name: no separator, no `..`.
/// `w3d` itself (any case, with or without `.exe`): a manifest must not make
/// w3d run itself with arguments of its choice.
fn is_w3d(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "w3d" || lower == "w3d.exe"
}

fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn tool(id: &str, value: &Value) -> Result<Tool, String> {
    let table = value
        .as_table()
        .ok_or_else(|| "Der Eintrag ist keine Tabelle.".to_string())?;
    let mut hints = Vec::new();
    for key in table.keys() {
        if !matches!(
            key.as_str(),
            "title" | "description" | "bin" | "version" | "source" | "auth" | "configure"
        ) {
            hints.push(unknown(&format!("tool.{id}."), key));
        }
    }

    let bin = match table.get("bin") {
        Some(Value::String(bin)) if is_w3d(bin) => {
            return Err(format!(
                "bin = \"{bin}\" ist nicht erlaubt: w3d selbst ist kein Werkzeug eines Workspace."
            ))
        }
        Some(Value::String(bin)) if plain_name(bin) => bin.clone(),
        Some(Value::String(bin)) => {
            return Err(format!("bin = \"{bin}\" ist kein einfacher Programmname."))
        }
        Some(_) => return Err("bin muss ein Text sein.".into()),
        None => return Err("Es fehlt bin, der Name des Programms.".into()),
    };

    let version = match table.get("version") {
        None => None,
        Some(Value::String(v)) => Some(
            Version::parse(v.trim_start_matches('v'))
                .map_err(|_| format!("version = \"{v}\" ist keine Versionsnummer wie 1.2.0."))?,
        ),
        Some(_) => return Err("version muss ein Text wie \"1.2.0\" sein.".into()),
    };

    let source = source(table.get("source"), &mut hints, id)?;
    let auth = auth(table.get("auth"), &mut hints, id)?;

    let configure = match table.get("configure") {
        None => Vec::new(),
        Some(Value::Table(values)) => values
            .iter()
            .map(|(key, value)| {
                let key = config_key(key, "configure:")?;
                let value = value
                    .as_str()
                    .ok_or_else(|| format!("configure: «{key}» muss ein Text sein."))?;
                if !config_value_ok(value) {
                    return Err(format!(
                        "configure: Der Wert von «{key}» muss eine einzige Zeile mit höchstens {MAX_VALUE} Zeichen sein, ohne Steuerzeichen, und darf nicht mit einem Bindestrich beginnen."
                    ));
                }
                Ok((key, value.to_string()))
            })
            .collect::<Result<_, String>>()?,
        Some(_) => {
            return Err(
                "configure ist eine Tabelle aus Einstellung und Wert, etwa configure = { \"base-url\" = \"https://…\" }."
                    .into(),
            )
        }
    };

    Ok(Tool {
        id: id.to_string(),
        title: str_field(value, "title").unwrap_or_else(|| id.to_string()),
        description: str_field(value, "description").unwrap_or_default(),
        bin,
        version,
        source,
        auth,
        configure,
        hints,
    })
}

fn source(value: Option<&Value>, hints: &mut Vec<Hint>, id: &str) -> Result<Source, String> {
    let table = value
        .and_then(Value::as_table)
        .ok_or_else(|| "Es fehlt source, woher das Programm kommt.".to_string())?;
    match table.get("type").and_then(Value::as_str) {
        Some("github-release") => {
            for key in table.keys() {
                if !matches!(key.as_str(), "type" | "repo" | "project") {
                    hints.push(unknown(&format!("tool.{id}.source."), key));
                }
            }
            let repo = table
                .get("repo")
                .and_then(Value::as_str)
                .ok_or("Bei github-release fehlt repo, etwa \"wir-drei-digital/m365-cli\".")?;
            let parts: Vec<&str> = repo.split('/').collect();
            if parts.len() != 2 || !parts.iter().all(|p| plain_name(p)) {
                return Err(format!(
                    "repo = \"{repo}\" ist nicht in der Form besitzer/name."
                ));
            }
            if !parts[0].eq_ignore_ascii_case(TRUSTED_OWNER) {
                return Err(format!(
                    "repo = \"{repo}\" gehört nicht {TRUSTED_OWNER}. w3d installiert nur Programme von {TRUSTED_OWNER}."
                ));
            }
            let project = match table.get("project") {
                None => None,
                Some(Value::String(p)) if plain_name(p) => Some(p.clone()),
                Some(_) => return Err("project ist kein einfacher Name.".into()),
            };
            Ok(Source::GithubRelease {
                repo: repo.to_string(),
                project,
            })
        }
        Some("icm") => {
            for key in table.keys() {
                if key != "type" {
                    hints.push(unknown(&format!("tool.{id}.source."), key));
                }
            }
            Ok(Source::Icm)
        }
        Some(other) => Err(format!(
            "source.type = \"{other}\" ist unbekannt, möglich sind github-release und icm."
        )),
        None => Err("Es fehlt source.type.".into()),
    }
}

fn auth(value: Option<&Value>, hints: &mut Vec<Hint>, id: &str) -> Result<Auth, String> {
    let Some(value) = value else {
        hints.push(Hint::new(
            "no_auth",
            "Das Werkzeug nennt keine Anmeldung (auth) und gilt als ohne.",
        ));
        return Ok(Auth::None);
    };
    let table = value.as_table().ok_or("auth muss eine Tabelle sein.")?;
    let kind = table
        .get("type")
        .and_then(Value::as_str)
        .ok_or("Es fehlt auth.type (browser, key oder none).")?;
    let allowed: &[&str] = match kind {
        "browser" => &["type"],
        "key" => &["type", "field", "key"],
        "none" => &["type"],
        other => {
            return Err(format!(
                "auth.type = \"{other}\" ist unbekannt, möglich sind browser, key und none."
            ))
        }
    };
    let fixed = match kind {
        "browser" => " w3d ruft die festen Befehle auf (auth status, auth login, auth logout).",
        "key" => " w3d ruft die festen Befehle auf (auth status, auth logout, config set).",
        _ => "",
    };
    for key in table.keys() {
        if matches!(key.as_str(), "status" | "login" | "logout" | "set") {
            // Commands come from the core; a manifest no longer names them.
            hints.push(Hint::new(
                "ignored_command",
                format!("tool.{id}.auth.{key} wird nicht mehr gelesen.{fixed}"),
            ));
        } else if !allowed.contains(&key.as_str()) {
            hints.push(unknown(&format!("tool.{id}.auth."), key));
        }
    }
    Ok(match kind {
        "browser" => Auth::Browser(Commands::fixed(true)),
        "key" => {
            let key = match table.get("key") {
                Some(Value::String(key)) => config_key(key, "auth.key:")?,
                Some(_) => return Err("auth.key muss ein Text sein.".into()),
                None => {
                    return Err(
                        "Bei auth.type = \"key\" fehlt auth.key, der Name der Einstellung für den Schlüssel, etwa \"api-key\"."
                            .into(),
                    )
                }
            };
            Auth::Key {
                commands: Commands::fixed(false),
                field: table
                    .get("field")
                    .and_then(Value::as_str)
                    .unwrap_or("Schlüssel")
                    .to_string(),
                set: config_set(&key),
            }
        }
        _ => Auth::None,
    })
}
