//! Signing a tool in and out through its own commands. A key goes to the CLI on
//! standard input only and is blacked out of anything the CLI answers.
use crate::manifest::{Auth, Entry, Source, Tool};
use crate::ports::{Command, LineSink, Output, Secret};
use crate::status::{first_line, locate, runs_from_our_folders, ToolStatus, ICM_AUTH};
use crate::{find_entry, App, Error};
use crate::{AuthState, InstallState};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuthReport {
    pub id: String,
    /// What the CLI said, with any key blacked out.
    pub output: String,
    pub status: ToolStatus,
}

/// What a sign-in needs from the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LoginNeeds {
    Browser,
    /// A key; `field` is its label.
    Key {
        field: String,
    },
    Nothing,
}

impl LoginNeeds {
    pub fn of(auth: &Auth) -> LoginNeeds {
        match auth {
            Auth::Browser(_) => LoginNeeds::Browser,
            Auth::Key { field, .. } => LoginNeeds::Key {
                field: field.clone(),
            },
            Auth::None => LoginNeeds::Nothing,
        }
    }
}

const BLACKED_OUT: &str = "***";

/// The answer to a second sign-in in the browser while one runs.
pub const BROWSER_BUSY: &str =
    "Es läuft schon eine Anmeldung im Browser. Schliess sie ab oder brich sie ab, dann starte die nächste.";

/// Blacks the key out of every text of a status: what the CLI said about its
/// sign-in, a reason and the hints.
pub fn redact_status(status: &mut ToolStatus, key: &Secret) {
    if let AuthState::Unknown { reason } = &mut status.auth {
        *reason = redact(reason, key);
    }
    if let InstallState::Unreadable { reason } = &mut status.install {
        *reason = redact(reason, key);
    }
    for hint in &mut status.hints {
        hint.message = redact(&hint.message, key);
    }
}

/// Empties the slot of the running sign-in when the sign-in ends, however.
struct Running<'a>(&'a std::sync::Mutex<Option<Arc<AtomicBool>>>);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = None;
        }
    }
}

/// Replaces every occurrence of the key in `text`: whole, trimmed, each of its
/// lines (whatever their length) and each word of four or more characters, so
/// a part the CLI echoes is gone too.
pub fn redact(text: &str, key: &Secret) -> String {
    let whole = key.expose();
    let lines: Vec<&str> = whole.split(['\r', '\n']).map(str::trim).collect();
    let mut needles: Vec<&str> = vec![whole, whole.trim()];
    needles.extend(whole.split_whitespace().filter(|w| w.chars().count() >= 4));
    needles.extend(lines);
    // Longest first, so a part never leaves the rest of a longer one behind.
    needles.sort_by_key(|n| std::cmp::Reverse(n.len()));
    let mut out = text.to_string();
    for needle in needles {
        if !needle.is_empty() {
            out = out.replace(needle, BLACKED_OUT);
        }
    }
    out
}

/// A key as it comes from a field or standard input: whitespace and line
/// breaks around it go, a line break inside is refused (the CLI would read
/// only its first line).
pub fn clean_key(key: &Secret) -> Result<Secret, Error> {
    let value = key.expose().trim();
    if value.contains(['\r', '\n']) {
        return Err(Error::failed(
            "Der Schlüssel enthält einen Zeilenumbruch. Gib ihn auf einer einzigen Zeile ein.",
        ));
    }
    Ok(Secret::new(value))
}

impl App {
    pub fn login_needs(&self, id: &str) -> Result<LoginNeeds, Error> {
        let tool = self.tool(id)?;
        if tool.source == Source::Icm {
            return Ok(LoginNeeds::Nothing);
        }
        Ok(LoginNeeds::of(&tool.auth))
    }

    /// `browser`: starts the sign-in command of the CLI and shows its output.
    /// `key`: hands the key to the set command on standard input.
    pub fn login(&self, id: &str, key: Option<Secret>) -> Result<AuthReport, Error> {
        self.login_with(id, key, None)
    }

    /// Like `login`; the lines a sign-in in the browser prints go to `on_line`
    /// while it runs (the address or the code to enter). Only one sign-in in
    /// the browser runs at a time: a second one is refused with a sentence.
    pub fn login_with(
        &self,
        id: &str,
        key: Option<Secret>,
        on_line: Option<LineSink>,
    ) -> Result<AuthReport, Error> {
        let tool = self.tool(id)?;
        let program = self.installed(&tool)?;
        match &tool.auth {
            Auth::None => Err(Error::failed(format!(
                "«{}» braucht keine Anmeldung.",
                tool.title
            ))),
            Auth::Browser(commands) => {
                let cancel = Arc::new(AtomicBool::new(false));
                let _running = {
                    let mut slot = self.login_cancel.lock().unwrap();
                    if slot.is_some() {
                        return Err(Error::failed(BROWSER_BUSY));
                    }
                    *slot = Some(cancel.clone());
                    Running(&self.login_cancel)
                };
                let output =
                    self.run_auth(&program, &commands.login, None, Some(cancel), on_line)?;
                self.finish(&tool, output, None, "Die Anmeldung")
            }
            Auth::Key { set, field, .. } => {
                let key = key.map(|k| clean_key(&k)).transpose()?;
                let key = key.filter(|k| !k.is_empty()).ok_or_else(|| {
                    Error::failed(format!(
                        "«{}» braucht zur Anmeldung den {field}.",
                        tool.title
                    ))
                })?;
                let output = self.run_auth_with_key(&program, set, key.clone())?;
                self.finish(&tool, output, Some(&key), "Die Anmeldung")
            }
        }
    }

    pub fn logout(&self, id: &str) -> Result<AuthReport, Error> {
        let tool = self.tool(id)?;
        let program = self.installed(&tool)?;
        let commands = tool
            .auth
            .commands()
            .ok_or_else(|| Error::failed(format!("«{}» hat keine Anmeldung.", tool.title)))?;
        let output = self.run_auth(&program, &commands.logout, None, None, None)?;
        self.finish(&tool, output, None, "Die Abmeldung")
    }

    fn tool(&self, id: &str) -> Result<Tool, Error> {
        let (icm, manifest) = self.current()?;
        match find_entry(&icm, &manifest, id)? {
            Entry::Tool(tool) => Ok(tool.as_ref().clone()),
            Entry::Bad(bad) => Err(Error::failed(format!(
                "«{}» ist im Manifest nicht lesbar: {}",
                bad.title, bad.reason
            ))),
        }
    }

    fn installed(&self, tool: &Tool) -> Result<PathBuf, Error> {
        if tool.source == Source::Icm {
            return Err(Error::failed(format!(
                "«{}» bringt der Workspace selbst mit. {ICM_AUTH}",
                tool.title
            )));
        }
        locate(
            self.env.as_ref(),
            self.runner.as_ref(),
            tool,
            self.probe_timeout,
        )
        .map(|found| found.path)
        .ok_or_else(|| {
            Error::failed(format!(
                "«{}» ist nicht installiert. Installiere es zuerst mit: w3d install {}",
                tool.title, tool.id
            ))
        })
    }

    fn run_auth_with_key(
        &self,
        program: &std::path::Path,
        args: &[String],
        key: Secret,
    ) -> Result<Output, Error> {
        self.run_auth(program, args, Some(key), None, None)
    }

    fn run_auth(
        &self,
        program: &std::path::Path,
        args: &[String],
        stdin: Option<Secret>,
        cancel: Option<Arc<AtomicBool>>,
        on_line: Option<LineSink>,
    ) -> Result<Output, Error> {
        if !runs_from_our_folders(self.env.as_ref(), program) {
            return Err(Error::failed(format!(
                "{} liegt nicht in ~/.icm/bin, w3d startet es nicht.",
                program.display()
            )));
        }
        let key = stdin.clone();
        // Only the sign-in in the browser streams its output; it waits for the
        // person and can be cancelled.
        let stream = cancel.is_some();
        self.runner
            .run(&Command {
                program: program.to_path_buf(),
                args: args.to_vec(),
                stdin,
                stream,
                on_line: if stream { on_line } else { None },
                timeout: if stream {
                    self.login_timeout
                } else {
                    self.command_timeout
                },
                cancel,
                env: Vec::new(),
            })
            .map_err(|e| {
                let e = match &key {
                    Some(key) => redact(&e, key),
                    None => e,
                };
                Error::failed(format!("{} ist gescheitert: {e}", program.display()))
            })
    }

    fn finish(
        &self,
        tool: &Tool,
        output: Output,
        key: Option<&Secret>,
        what: &str,
    ) -> Result<AuthReport, Error> {
        let clean = |text: &str| match key {
            Some(key) => redact(text, key),
            None => text.to_string(),
        };
        if !output.success() {
            let said = first_line(&clean(&output.stderr))
                .or_else(|| first_line(&clean(&output.stdout)))
                .unwrap_or_else(|| format!("Exit {:?}", output.code));
            return Err(Error::failed(format!(
                "{what} von «{}» ist gescheitert: {said}",
                tool.title
            )));
        }
        let mut text = clean(&output.stdout);
        let err = clean(&output.stderr);
        if !err.trim().is_empty() {
            text.push_str(&err);
        }
        let mut status = self.tool_status(&tool.id)?;
        if let Some(key) = key {
            redact_status(&mut status, key);
        }
        Ok(AuthReport {
            id: tool.id.clone(),
            output: text,
            status,
        })
    }
}
