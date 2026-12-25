//! The git of the connected cloud. `https://cloud.example.com` serves its ICMs
//! at `https://git.cloud.example.com/<icm>.git`, always without a port. Only
//! there does git get the token of the app; every other server is the person's
//! own affair.
//!
//! git gets the token through a credential helper: `w3d cloud git-credential`,
//! which reads and answers git's credential protocol (`gitcredentials(7)`).
//! The token is made anew for each call of git and stands in no file, no
//! argument and no message; it goes only to the standard output git reads.
use crate::cloud::{self, Refresh};
use crate::ports::Secret;
use crate::{lock, App, Error};
use std::io::Read;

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

/// Why the helper gives git no token, each with one sentence that says what to
/// do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    NotConnected,
    Expired,
    Revoked,
    ByCode,
    Unreachable,
    Busy,
    /// The keychain or the lock file; `w3d cloud status` names the reason.
    NoSignIn,
}

impl Stop {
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
/// when protocol or host is missing or named twice, when a user is named, or
/// when the input breaks off, is too long or is no such list.
fn read_asked(input: &mut dyn Read) -> Option<Asked> {
    let mut bytes = Vec::new();
    input.take(MAX_INPUT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_INPUT {
        return None;
    }
    let (mut protocol, mut host) = (None, None);
    for line in bytes.split(|&b| b == b'\n') {
        if line.is_empty() {
            break;
        }
        let cut = line.iter().position(|&b| b == b'=')?;
        let (key, value) = (&line[..cut], &line[cut + 1..]);
        let slot = match key {
            b"protocol" => &mut protocol,
            b"host" => &mut host,
            b"username" => return None,
            _ => continue,
        };
        if slot.replace(value.to_vec()).is_some() {
            return None;
        }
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
    /// asks neither the keychain nor the network.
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

    /// A fresh access token for the git of the cloud at `origin`.
    fn git_token(&self, origin: &str) -> Result<Secret, Stop> {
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
