//! The git of the connected cloud. `https://cloud.example.com` serves its ICMs
//! at `https://git.cloud.example.com/<icm>.git`, always without a port. Only
//! there does git get the token of the app; every other server is the person's
//! own affair.
//!
//! git gets the token through a credential helper: `w3d cloud git-credential`,
//! which `cloud_fetch` writes into the config of the clone and nowhere else.
//! The token is made anew for each call of git and stands in no file, no
//! argument and no message; it goes only to the standard output git reads.
use crate::cloud::{self, Refresh};
use crate::frame::one_line;
use crate::ports::{Os, Secret};
use crate::{lock, App, Error};
use std::io::Read;
use std::path::Path;

/// The user the git of the cloud expects; the password is the token.
const USER: &str = "w3d";

/// The most a call of git to the helper may say.
const MAX_INPUT: u64 = 64 * 1024;

/// The host the cloud at `origin` serves its ICMs from. A cloud reached by a
/// bare IP address has none.
pub fn git_host(origin: &str) -> Option<String> {
    let url = url::Url::parse(origin).ok()?;
    Some(format!("git.{}", url.domain()?))
}

/// Whether git asks for the git of the cloud at `origin`: `https` and exactly
/// its git host, byte for byte. A port, another case, a trailing dot or
/// anything around the name makes it another server. This is the one rule for
/// the fetch and for the credential helper.
pub fn is_own(origin: &str, protocol: &[u8], host: &[u8]) -> bool {
    protocol == b"https" && git_host(origin).is_some_and(|own| own.as_bytes() == host)
}

/// The same rule for a remote as it is written, before anyone tidies it up:
/// a user, a port or capitals in it stay and make it foreign.
pub fn is_own_remote(origin: &str, remote: &str) -> bool {
    remote
        .split_once("://")
        .and_then(|(protocol, rest)| Some((protocol, rest.split_once('/')?.0)))
        .is_some_and(|(protocol, host)| is_own(origin, protocol.as_bytes(), host.as_bytes()))
}

/// `text` as one word for sh, whatever stands in it.
fn sh_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The settings `git clone -c` writes into the config of the clone: the first
/// one, empty, drops every helper from the config of the system and of the
/// person for this host, so none of them stores the token (one given on the
/// command line or by environment comes after it); the second one names
/// `program`; the third one the user, so a `credential.username` the person set
/// for all servers does not count here. The last one keeps git from following a
/// redirect of this host: git does so before the sign-in, and the helper of the
/// person would then sign in at whatever server it leads to. `None` when
/// `program` is no existing file with an absolute path of plain text.
pub(crate) fn clone_settings(os: Os, program: &Path, origin: &str) -> Option<[String; 4]> {
    let host = git_host(origin)?;
    let key = format!("credential.https://{host}");
    if !program.is_absolute() || !program.is_file() {
        return None;
    }
    let mut path = program.to_str()?.to_string();
    if path.chars().any(char::is_control) {
        return None;
    }
    if os == Os::Windows {
        // git runs the line with its own sh.
        path = path.replace('\\', "/");
    }
    let line = format!(
        "!{} cloud git-credential --cloud {}",
        sh_quoted(&path),
        sh_quoted(origin)
    );
    Some([
        format!("{key}.helper="),
        format!("{key}.helper={line}"),
        format!("{key}.username={USER}"),
        format!("http.https://{host}.followRedirects=false"),
    ])
}

/// Who commits in a clone from the cloud at `origin`, from its `GET /api/me`:
/// name and address. The cloud takes only commits from `<actor>@<git host>`;
/// `None` when it names no address of just this form.
fn committer(me: &serde_json::Value, origin: &str) -> Option<(String, String)> {
    let address = me.get("commit_address")?.as_str()?;
    let (actor, host) = address.split_once('@')?;
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let proper = actor.bytes().next().is_some_and(plain)
        && actor.bytes().all(|b| plain(b) || b"._-".contains(&b));
    if !proper || host != git_host(origin)? {
        return None;
    }
    let name = one_line(me.get("name").and_then(|n| n.as_str()).unwrap_or(""));
    let words: Vec<&str> = name.split_whitespace().collect();
    let name = if words.is_empty() {
        actor.to_string()
    } else {
        words.join(" ")
    };
    Some((name, address.to_string()))
}

/// Why the helper gives git no token, each with one sentence that says what to
/// do. `cloud_fetch` finds the same sentence in what git printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    NotConnected,
    Expired,
    Revoked,
    ByCode,
    Unreachable,
    Busy,
    /// The store of the sign-in or the lock file; `w3d cloud status` names the reason.
    NoSignIn,
    /// `SSL_CERT_FILE` names a file of no use; `w3d cloud status` says why.
    CertFile,
}

impl Stop {
    pub(crate) const ALL: [Stop; 8] = [
        Stop::NotConnected,
        Stop::Expired,
        Stop::Revoked,
        Stop::ByCode,
        Stop::Unreachable,
        Stop::Busy,
        Stop::NoSignIn,
        Stop::CertFile,
    ];

    pub(crate) fn sentence(self, origin: &str) -> String {
        match self {
            Stop::NotConnected => format!(
                "Dieser Rechner ist nicht mit {origin} verbunden, verbinde ihn mit: w3d cloud connect {origin}"
            ),
            Stop::Expired => format!(
                "Die Anmeldung an {origin} ist abgelaufen, verbinde diesen Rechner neu mit: w3d cloud connect {origin}"
            ),
            Stop::Revoked => format!(
                "Jemand hat diesen Rechner in der Cloud getrennt, verbinde ihn neu mit: w3d cloud connect {origin}"
            ),
            Stop::ByCode => format!(
                "Dieser Rechner ist nur mit einem Code verbunden, für git verbinde ihn im Browser mit: w3d cloud connect {origin}"
            ),
            Stop::Unreachable => {
                format!("{origin} ist gerade nicht erreichbar, versuche es gleich noch einmal.")
            }
            Stop::Busy => lock::BUSY.to_string(),
            Stop::NoSignIn => "w3d kommt nicht an die gespeicherte Anmeldung dieses Rechners, den Grund zeigt dir: w3d cloud status".to_string(),
            Stop::CertFile => "Die Datei, die SSL_CERT_FILE nennt, gibt w3d kein Zertifikat, den Grund zeigt dir: w3d cloud status".to_string(),
        }
    }
}

/// What the helper writes for git (`stdout`, with the token) and for the
/// person (`stderr`, never with one).
#[derive(Debug, Clone, PartialEq)]
pub struct HelperAnswer {
    pub stdout: Secret,
    pub stderr: String,
}

impl HelperAnswer {
    fn nothing() -> Self {
        HelperAnswer {
            stdout: Secret::new(""),
            stderr: String::new(),
        }
    }

    fn token(token: &Secret) -> Self {
        HelperAnswer {
            stdout: Secret::new(format!("username={USER}\npassword={}\n", token.expose())),
            stderr: String::new(),
        }
    }

    /// `quit` keeps git from asking another helper or the person: a password
    /// typed there would not help.
    fn stop(why: Stop, origin: &str) -> Self {
        HelperAnswer {
            stdout: Secret::new("quit=1\n"),
            stderr: format!("{}\n", why.sentence(origin)),
        }
    }
}

/// The server git asks for, as it wrote it.
struct Asked {
    protocol: Vec<u8>,
    host: Vec<u8>,
}

/// Reads one description of git's credential protocol: `key=value` lines up to
/// a blank line or the end. Keys this helper does not know are skipped. `None`
/// when protocol or host is missing, when one of these or the user is named
/// twice, when another user than ours is named, or when the input breaks off,
/// is too long or is no such list.
fn read_asked(input: &mut dyn Read) -> Option<Asked> {
    let mut bytes = Vec::new();
    input.take(MAX_INPUT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_INPUT {
        return None;
    }
    let (mut protocol, mut host, mut user) = (None, None, None);
    for line in bytes.split(|&b| b == b'\n') {
        if line.is_empty() {
            break;
        }
        let cut = line.iter().position(|&b| b == b'=')?;
        let (key, value) = (&line[..cut], &line[cut + 1..]);
        let slot = match key {
            b"protocol" => &mut protocol,
            b"host" => &mut host,
            b"username" => &mut user,
            _ => continue,
        };
        if slot.replace(value.to_vec()).is_some() {
            return None;
        }
    }
    if user.is_some_and(|u| u != USER.as_bytes()) {
        return None;
    }
    Some(Asked {
        protocol: protocol?,
        host: host?,
    })
}

impl App {
    /// The credential helper of git. For `get` and the git host of the cloud
    /// this machine is connected to now it renews the sign-in and answers the
    /// token. For any other server and any other action it says nothing and
    /// asks neither the store nor the network.
    ///
    /// `written_for` is the cloud the helper line of the clone was written
    /// for. It only decides whether a clone whose cloud is gone gets a
    /// sentence, never whether git gets a token.
    pub fn git_credential(
        &self,
        action: &str,
        written_for: Option<&str>,
        input: &mut dyn Read,
    ) -> HelperAnswer {
        if action != "get" {
            return HelperAnswer::nothing();
        }
        let Some(asked) = read_asked(input) else {
            return HelperAnswer::nothing();
        };
        let own = |origin: &String| is_own(origin, &asked.protocol, &asked.host);
        if let Some(origin) = self.config().cloud.map(|c| c.origin).filter(own) {
            return match self.git_token(&origin) {
                Ok(token) => HelperAnswer::token(&token),
                Err(why) => HelperAnswer::stop(why, &origin),
            };
        }
        match written_for.and_then(|w| cloud::origin(w).ok()).filter(own) {
            Some(origin) => HelperAnswer::stop(Stop::NotConnected, &origin),
            None => HelperAnswer::nothing(),
        }
    }

    /// Name and address for commits in a clone from the cloud at `origin`.
    pub(crate) fn committer(&self, origin: &str) -> Option<(String, String)> {
        committer(&self.me(origin)?, origin)
    }

    /// A fresh access token for the git of the cloud at `origin`.
    fn git_token(&self, origin: &str) -> Result<Secret, Stop> {
        self.http.ready().map_err(|_| Stop::CertFile)?;
        let renewed = self.refresh(origin).map_err(|e| match e {
            Error::Failed(message) if message == lock::BUSY => Stop::Busy,
            _ => Stop::NoSignIn,
        })?;
        match renewed {
            Refresh::Tokens(tokens) => match tokens.get("access_token").map(|t| t.as_str()) {
                // One word of plain characters: a line break in it would write
                // lines of its own into the answer.
                Some(Some(token))
                    if !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic()) =>
                {
                    Ok(Secret::new(token))
                }
                Some(_) => Err(Stop::Unreachable),
                None => Err(Stop::ByCode),
            },
            Refresh::Refused => Err(Stop::Expired),
            Refresh::Revoked => Err(Stop::Revoked),
            Refresh::Unreachable(_) => Err(Stop::Unreachable),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn on_windows_the_path_is_written_for_the_sh_of_git() {
        // A file with a backslash in its name stands for a path of Windows.
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join(r"Anna Muster\w3d.exe");
        std::fs::write(&program, "fake").unwrap();
        let [reset, line, ..] =
            clone_settings(Os::Windows, &program, "https://cloud.example.com").unwrap();
        assert_eq!(reset, "credential.https://git.cloud.example.com.helper=");
        assert!(!line.contains('\\'), "{line}");
        assert!(line.contains("/Anna Muster/w3d.exe' cloud git-credential"));
    }
}
