//! Puts `~/.icm/bin` in front of the path of the person: on Mac and Linux by a
//! marked line in the profile of the shell, on Windows in the path of the user.
//! Says what it did and never adds anything twice.
use crate::ports::{Env, Os};
use crate::status::bin_dir;
use serde::Serialize;
use std::path::PathBuf;

pub const MARKER: &str = "# added by w3d: the CLIs of the ICM";
const LINE: &str = "export PATH=\"$HOME/.icm/bin:$PATH\"";

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PathChange {
    /// This process already sees the folder in its path.
    AlreadyThere,
    /// The profile already has our line; a new terminal picks it up.
    AlreadyInProfile {
        file: PathBuf,
    },
    AddedToProfile {
        file: PathBuf,
    },
    AddedToUserPath,
    Failed {
        reason: String,
    },
}

impl PathChange {
    pub fn message(&self) -> Option<String> {
        match self {
            PathChange::AlreadyThere | PathChange::AlreadyInProfile { .. } => None,
            PathChange::AddedToProfile { file } => Some(format!(
                "~/.icm/bin steht jetzt vorn im Pfad: eine Zeile in {}. Ein neues Terminal findet die Programme.",
                file.display()
            )),
            PathChange::AddedToUserPath => Some(
                "~/.icm/bin steht jetzt vorn im Pfad deines Benutzers. Ein neues Terminal findet die Programme."
                    .into(),
            ),
            PathChange::Failed { reason } => Some(format!(
                "~/.icm/bin liess sich nicht in den Pfad eintragen: {reason}"
            )),
        }
    }
}

pub fn ensure(env: &dyn Env) -> PathChange {
    let dir = bin_dir(env);
    if env.path().iter().any(|p| p == &dir) {
        return PathChange::AlreadyThere;
    }
    match env.os() {
        Os::Windows => windows(env, &dir),
        Os::Mac | Os::Linux => profile(env),
    }
}

fn profile(env: &dyn Env) -> PathChange {
    let Some(file) = env.shell_profile() else {
        return PathChange::Failed {
            reason: "Es ist kein Profil der Shell bekannt.".into(),
        };
    };
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            return PathChange::Failed {
                reason: format!("{} ist nicht lesbar: {e}", file.display()),
            }
        }
    };
    // Our line counts, not the marker: a marker left without its line (the
    // person deleted the line) gets the line again.
    if text.lines().any(|l| l.trim() == LINE) {
        return PathChange::AlreadyInProfile { file };
    }
    let mut added = String::new();
    if !text.is_empty() && !text.ends_with('\n') {
        added.push('\n');
    }
    if text.lines().any(|l| l.trim() == MARKER) {
        // The marker is there already: only the line comes back.
        added.push_str(&format!("{LINE}\n"));
    } else {
        added.push_str(&format!("\n{MARKER}\n{LINE}\n"));
    }
    // Appended, never rewritten: what the person has in the profile stays
    // exactly as it is, even if another program writes to it meanwhile.
    let appended = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .and_then(|mut f| std::io::Write::write_all(&mut f, added.as_bytes()));
    match appended {
        Ok(()) => PathChange::AddedToProfile { file },
        Err(e) => PathChange::Failed {
            reason: format!("{} ist nicht schreibbar: {e}", file.display()),
        },
    }
}

fn windows(env: &dyn Env, dir: &std::path::Path) -> PathChange {
    let wanted = dir.to_string_lossy().to_string();
    let entries = match env.user_path() {
        Ok(entries) => entries,
        Err(reason) => return PathChange::Failed { reason },
    };
    let same = |e: &String| {
        e.trim_end_matches(['\\', '/'])
            .eq_ignore_ascii_case(&wanted)
    };
    if entries.iter().any(same) {
        return PathChange::AlreadyThere;
    }
    let mut new = vec![wanted];
    new.extend(entries);
    match env.set_user_path(&new) {
        Ok(()) => PathChange::AddedToUserPath,
        Err(reason) => PathChange::Failed { reason },
    }
}
