//! The connection to the cloud (the Hub): sign-in in the browser or by device
//! code, the refresh token in the store of the system (`ports::Secrets`: the
//! keychain, on Linux a file), the address in the config. The token only ever
//! goes to the address that issued it.
//!
//! Two ways in, with two credentials (`apps/hub/lib/hub/auth.ex`, `tokens_for`):
//!
//! * **In the browser** (`cloud_browser_start`, `cloud_browser_wait`): the app
//!   opens `/connect/device` with PKCE and a callback on 127.0.0.1, the person
//!   confirms, the app redeems the code at `POST /api/auth/device/redeem`. The
//!   Hub answers an `access_token` of scope `app`, which may read
//!   `GET /api/icms`, `GET /api/me`, its own entry of `GET /api/devices` and end
//!   itself (`HubWeb.Plugs.Actor`, `@app_routes`).
//! * **By device code** (`cloud_connect`, `cloud_poll`), for a machine without
//!   a browser: the Hub opens a device of credential `runner` and answers a
//!   `runner_token`, never an `access_token`. With it the cloud names neither
//!   the person nor the ICMs, and the window says so.
//!
//! The access token lives only in memory, for the life of the process. Each
//! renewal replaces the stored refresh token. Whatever reads, renews,
//! stores or forgets that token holds the lock of `lock.rs` meanwhile.
use crate::config::CloudRef;
use crate::lock::{self, Held};
use crate::loopback::{self, Outcome, Page};
use crate::manifest::Hint;
use crate::ports::{HttpRequest, HttpResponse, Secret};
use crate::{App, Error};
use serde::{Deserialize, Serialize};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

pub const SERVICE: &str = "digital.wirdrei.companion";
pub const ACCOUNT: &str = "refresh-token";
pub const CLIENT_NAME: &str = "w3d";
/// What the Hub asks after `slow_down` when it names no number.
pub const DEFAULT_SLOW_DOWN: u64 = 10;

/// How long one exchange with the cloud under the lock may take, the lookup of
/// the name aside, which has no limit. A renewal tries twice at most: both
/// limits together fit into the minute the Hub still takes the token before, and
/// into the wait of others for the lock (`lock::LOCK_WAIT`).
pub const RENEW_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// A device code that waits for its confirmation. Only in memory.
#[derive(Debug, Clone)]
pub struct Pending {
    origin: String,
    device_code: Secret,
    interval: u64,
    expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeviceStart {
    pub origin: String,
    pub user_code: String,
    /// Where the person confirms the code.
    pub verify_url: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Poll {
    Waiting {
        interval: u64,
    },
    Connected {
        origin: String,
        /// What the cloud gave this machine; a device code gives a runner.
        credential: Option<Credential>,
    },
    Expired,
}

/// The kind of connection the cloud gave this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Credential {
    /// Signed in in the browser: the cloud names the person and the ICMs.
    App,
    /// Connected by device code: a Runner, for which the cloud names neither.
    Runner,
}

/// Who this machine acts for, as `GET /api/me` says.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Person {
    pub name: String,
    pub email: String,
}

/// This machine as the cloud knows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CloudDevice {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CloudStatus {
    NotConnected,
    Connected {
        origin: String,
        credential: Option<Credential>,
        /// Only with a sign-in in the browser.
        person: Option<Person>,
        device: Option<CloudDevice>,
    },
    /// Someone ended this device in the cloud. Token and address are gone;
    /// `origin` is for «Neu verbinden».
    Revoked {
        origin: String,
        reason: String,
    },
    /// The sign-in ended; connect again.
    Expired {
        origin: String,
        reason: String,
    },
    /// Connected, but the cloud cannot be reached right now.
    Unreachable {
        origin: String,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CloudIcm {
    pub id: String,
    pub name: String,
    /// The HTTPS remote of the ICM's own git, where `cloud_fetch` clones from.
    pub remote_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CloudIcms {
    pub icms: Vec<CloudIcm>,
    pub hints: Vec<Hint>,
}

/// A sign-in in the browser as it starts: the address, the port of the
/// callback, and the address to open by hand when the browser did not open.
/// Neither `state` nor the challenge shows except in `manual_url`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BrowserStart {
    pub origin: String,
    pub port: u16,
    pub manual_url: Option<String>,
}

/// What `cloud_disconnect` did at the cloud.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Disconnected {
    /// The cloud ended the device.
    pub signed_out: bool,
    /// Why not, when it could not.
    pub note: Option<String>,
}

/// A sign-in in the browser that waits for its callback. Only in memory.
pub(crate) struct Attempt {
    origin: String,
    verifier: Secret,
    state: Secret,
    listener: TcpListener,
    deadline: Instant,
    cancel: Arc<AtomicBool>,
}

/// The one sign-in in the browser: started (`attempt`) and while it waits
/// (`running`, its cancel switch).
#[derive(Default)]
pub(crate) struct SignIn {
    attempt: Option<Attempt>,
    running: Option<Arc<AtomicBool>>,
}

/// Clears `running` when the wait ends, however it ends.
struct Waiting<'a>(&'a std::sync::Mutex<SignIn>, Arc<AtomicBool>);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if slot
            .running
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(r, &self.1))
        {
            slot.running = None;
        }
    }
}

pub const SIGN_IN_BUSY: &str =
    "Es läuft schon eine Verbindung im Browser. Schliess sie dort ab oder brich sie ab, dann starte die nächste.";

const REVOKED: &str = "Dieser Rechner ist nicht mehr verbunden. Jemand hat ihn in der Cloud getrennt. Verbinde ihn neu, wenn du ihn wieder brauchst.";

/// The stored sign-in: the token together with the address that issued it.
#[derive(Serialize, Deserialize)]
struct Stored {
    origin: String,
    refresh_token: String,
}

fn parse(text: &Secret) -> Option<Stored> {
    serde_json::from_str(text.expose()).ok()
}

/// The origin of a cloud: `https`, or `http` on this machine for tests. No
/// path, no query, no user or password. Without a scheme, `https://` is meant.
pub fn origin(input: &str) -> Result<String, Error> {
    let refuse =
        |why: &str| Error::failed(format!("«{input}» ist keine Adresse einer Cloud: {why}"));
    let trimmed = input.trim();
    // An address typed without scheme (`name.wirdrei.cloud`) means https.
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let url = url::Url::parse(&with_scheme).map_err(|_| refuse("keine gültige Adresse"))?;
    let host = url.host_str().ok_or_else(|| refuse("es fehlt der Name"))?;
    let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]") || host.ends_with(".localhost");
    match url.scheme() {
        "https" => {}
        "http" if local => {}
        _ => return Err(refuse("nur https ist erlaubt")),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(refuse("Zugangsdaten gehören nicht in die Adresse"));
    }
    if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
        return Err(refuse(
            "nur die Adresse ohne Pfad, etwa https://name.wirdrei.cloud",
        ));
    }
    Ok(url.origin().ascii_serialization())
}

fn json(body: Vec<u8>) -> Option<serde_json::Value> {
    serde_json::from_slice(&body).ok()
}

/// The answer to a refresh.
pub(crate) enum Refresh {
    Tokens(serde_json::Value),
    Refused,
    /// The device or its person ended; token and address are forgotten.
    Revoked,
    Unreachable(String),
}

/// The answer to a request with the access token.
enum Authorized {
    Response(HttpResponse),
    /// The cloud gave this machine no access token (a device code).
    NoAccess,
    Refused,
    Revoked,
    Unreachable(String),
}

fn credential_of(tokens: &serde_json::Value) -> Option<Credential> {
    if tokens.get("access_token").is_some() {
        Some(Credential::App)
    } else if tokens.get("runner_token").is_some() {
        Some(Credential::Runner)
    } else {
        None
    }
}

/// The text field `key` of `value`, if there is one.
fn text(value: &serde_json::Value, pointer: &str) -> Option<String> {
    value.pointer(pointer)?.as_str().map(str::to_string)
}

impl App {
    pub fn cloud_connect(&self, input: &str) -> Result<DeviceStart, Error> {
        let origin = origin(input)?;
        let request = HttpRequest::post_json(
            format!("{origin}/api/auth/device/start"),
            &serde_json::json!({ "client_name": CLIENT_NAME }),
        );
        let response = self
            .http
            .send(&request)
            .map_err(|e| Error::failed(format!("{origin} ist nicht erreichbar: {e}")))?;
        match response.status {
            200 => {}
            429 => {
                return Err(Error::failed(
                    "Die Cloud hat gerade zu viele offene Anmeldungen. Versuche es in ein paar Minuten wieder.",
                ))
            }
            status => {
                return Err(Error::failed(format!(
                    "{origin} antwortete mit {status}. Ist das die Adresse deiner Cloud?"
                )))
            }
        }
        let body = response.read_all().map_err(Error::failed)?;
        let start = json(body)
            .ok_or_else(|| Error::failed(format!("{origin} gab keine lesbare Antwort.")))?;
        let text = |k: &str| start.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let number =
            |k: &str, default: u64| start.get(k).and_then(|v| v.as_u64()).unwrap_or(default);
        let (Some(user_code), Some(device_code)) = (text("user_code"), text("device_code")) else {
            return Err(Error::failed(format!("{origin} nennt keinen Code.")));
        };
        let expires_in = number("expires_in", 600);
        let interval = number("interval", 5).max(1);
        *self.pending.lock().expect("pending lock") = Some(Pending {
            origin: origin.clone(),
            device_code: Secret::new(device_code),
            interval,
            expires_at: self.env.now() + expires_in,
        });
        Ok(DeviceStart {
            verify_url: format!("{origin}/connect/device"),
            origin,
            user_code,
            expires_in,
            interval,
        })
    }

    /// The address where the person confirms the waiting code, for «Im
    /// Browser öffnen». Built from the address the person entered, never from
    /// an answer of the cloud: https, or http only on this machine.
    pub fn cloud_verify_url(&self) -> Result<String, Error> {
        let pending = self.pending.lock().expect("pending lock").clone();
        let pending = pending.ok_or_else(|| {
            Error::failed("Es wartet keine Verbindung. Starte sie mit: w3d cloud connect <adresse>")
        })?;
        Ok(format!("{}/connect/device", origin(&pending.origin)?))
    }

    /// One poll: `202` waits, `429` waits longer, `200` stores the token, and
    /// any other answer means the code expired. No answer at all keeps waiting.
    pub fn cloud_poll(&self) -> Result<Poll, Error> {
        let mut guard = self.pending.lock().expect("pending lock");
        let Some(pending) = guard.clone() else {
            return Err(Error::failed(
                "Es wartet keine Verbindung. Starte sie mit: w3d cloud connect <adresse>",
            ));
        };
        if self.env.now() >= pending.expires_at {
            *guard = None;
            return Ok(Poll::Expired);
        }
        let request = HttpRequest::post_json(
            format!("{}/api/auth/device/poll", pending.origin),
            &serde_json::json!({ "device_code": pending.device_code.expose() }),
        );
        let response = match self.http.send(&request) {
            Ok(response) => response,
            Err(_) => {
                return Ok(Poll::Waiting {
                    interval: pending.interval,
                })
            }
        };
        match response.status {
            202 => Ok(Poll::Waiting {
                interval: pending.interval,
            }),
            429 => {
                let asked = response
                    .read_all()
                    .ok()
                    .and_then(json)
                    .and_then(|b| b.get("interval")?.as_u64())
                    .unwrap_or(DEFAULT_SLOW_DOWN);
                let interval = asked.max(pending.interval + 5);
                guard.as_mut().expect("pending").interval = interval;
                Ok(Poll::Waiting { interval })
            }
            200 => {
                *guard = None;
                let tokens = response.read_all().ok().and_then(json);
                let refresh = tokens
                    .as_ref()
                    .and_then(|t| t.get("refresh_token")?.as_str())
                    .ok_or_else(|| {
                        Error::failed("Die Cloud gab kein Token zum Erneuern zurück.")
                    })?;
                self.connect_with(&pending.origin, refresh)?;
                Ok(Poll::Connected {
                    origin: pending.origin,
                    credential: tokens.as_ref().and_then(credential_of),
                })
            }
            _ => {
                *guard = None;
                Ok(Poll::Expired)
            }
        }
    }

    /// Starts a sign-in in the browser: a listener on 127.0.0.1, a fresh
    /// verifier and `state`, and `/connect/device` of the cloud in the
    /// browser. Then `cloud_browser_wait` waits for the callback. One at a
    /// time; a started one that ran out of time gives way.
    pub fn cloud_browser_start(&self, input: &str) -> Result<BrowserStart, Error> {
        let origin = origin(input)?;
        // Before the person confirms something the app could not finish.
        self.http.ready().map_err(Error::failed)?;
        let mut slot = self.sign_in.lock().expect("sign-in lock");
        match &slot.attempt {
            Some(attempt) if Instant::now() < attempt.deadline => {
                return Err(Error::failed(SIGN_IN_BUSY))
            }
            Some(_) => slot.attempt = None,
            None if slot.running.is_some() => return Err(Error::failed(SIGN_IN_BUSY)),
            None => {}
        }
        let refused_port = |e: String| {
            Error::failed(format!(
                "Die App konnte auf diesem Rechner keinen Port für die Rückmeldung aus dem Browser öffnen ({e}). Versuche es noch einmal oder verbinde mit Code."
            ))
        };
        let listener = loopback::bind().map_err(|e| refused_port(e.to_string()))?;
        let port = listener
            .local_addr()
            .map_err(|e| refused_port(e.to_string()))?
            .port();
        if port < 1024 {
            return Err(refused_port(format!("Port {port}")));
        }
        let random = || {
            loopback::random().map_err(|e| {
                Error::failed(format!(
                    "Das System gab keine Zufallszahlen für die Anmeldung her: {e}"
                ))
            })
        };
        let verifier = random()?;
        let state = random()?;
        let mut url = url::Url::parse(&format!("{origin}/connect/device"))
            .map_err(|e| Error::failed(format!("{origin} gibt keine Adresse her: {e}")))?;
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("port", &port.to_string())
                .append_pair("state", state.expose())
                .append_pair("code_challenge", &loopback::challenge(verifier.expose()))
                .append_pair("code_challenge_method", "S256");
            if let Some(name) = self.env.host_name().and_then(|n| loopback::device_name(&n)) {
                query.append_pair("name", &name);
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        slot.attempt = Some(Attempt {
            origin: origin.clone(),
            verifier,
            state,
            listener,
            deadline: Instant::now() + self.callback_timeout,
            cancel: cancel.clone(),
        });
        slot.running = Some(cancel);
        drop(slot);
        let manual_url = self
            .browser
            .open(url.as_str())
            .err()
            .map(|_| url.to_string());
        Ok(BrowserStart {
            origin,
            port,
            manual_url,
        })
    }

    /// Waits for the callback of the started sign-in, redeems its code and
    /// stores the refresh token. The listener closes as soon
    /// as the valid callback came, or on the deadline or a cancel.
    pub fn cloud_browser_wait(&self) -> Result<CloudStatus, Error> {
        let attempt = {
            let mut slot = self.sign_in.lock().expect("sign-in lock");
            slot.attempt.take()
        };
        let Some(Attempt {
            origin,
            verifier,
            state,
            listener,
            deadline,
            cancel,
        }) = attempt
        else {
            return Err(Error::failed(
                "Es wartet keine Verbindung im Browser. Starte sie mit: w3d cloud connect <adresse>",
            ));
        };
        let _waiting = Waiting(&self.sign_in, cancel.clone());
        let outcome = loopback::wait(&listener, &state, deadline, &cancel);
        // From here no second callback finds anyone.
        drop(listener);
        let (code, stream) = match outcome {
            Outcome::Code(code, stream) => (code, stream),
            Outcome::Cancelled => {
                return Err(Error::failed("Die Verbindung im Browser ist abgebrochen."))
            }
            Outcome::TimedOut => {
                return Err(Error::failed(
                    "Die Zeit ist abgelaufen: Aus dem Browser kam keine Bestätigung. Verbinde noch einmal.",
                ))
            }
            Outcome::Broken(e) => {
                return Err(Error::failed(format!(
                    "Die App konnte nicht mehr auf die Rückmeldung aus dem Browser warten: {e}"
                )))
            }
        };
        match self.redeem(&origin, &code, &verifier) {
            Ok(access) => {
                loopback::answer(
                    &stream,
                    Page::Done {
                        origin: origin.clone(),
                    },
                );
                Ok(self.connected(&origin, Some(access)))
            }
            Err((page, error)) => {
                loopback::answer(&stream, page);
                Err(error)
            }
        }
    }

    /// Stops the sign-in in the browser: the port is free at once when nobody
    /// waits yet, else within a moment, and the wait fails with «abgebrochen».
    pub fn cancel_cloud_browser(&self) {
        let mut slot = self.sign_in.lock().expect("sign-in lock");
        if let Some(running) = &slot.running {
            running.store(true, Ordering::SeqCst);
        }
        if slot.attempt.take().is_some() {
            slot.running = None;
        }
    }

    /// `POST /api/auth/device/redeem` with code and verifier in the JSON body.
    /// On success the refresh token is stored, the address in the
    /// config, and the access token comes back. No text names code, verifier
    /// or a token.
    fn redeem(
        &self,
        origin: &str,
        code: &Secret,
        verifier: &Secret,
    ) -> Result<Secret, (Page, Error)> {
        let request = HttpRequest::post_json(
            format!("{origin}/api/auth/device/redeem"),
            &serde_json::json!({ "code": code.expose(), "code_verifier": verifier.expose() }),
        )
        .header("accept", "application/json");
        let response = self.http.send(&request).map_err(|e| {
            (
                Page::Failed,
                Error::failed(format!(
                    "{origin} war beim Abschluss der Anmeldung nicht erreichbar ({e}). Verbinde noch einmal."
                )),
            )
        })?;
        match response.status {
            200 => {}
            401 => {
                return Err((
                    Page::Rejected,
                    Error::failed(
                        "Die Cloud hat die Anmeldung abgelehnt. Vielleicht hat die Bestätigung zu lange gedauert oder der Browser ist inzwischen abgemeldet. Verbinde noch einmal.",
                    ),
                ))
            }
            status => {
                return Err((
                    Page::Failed,
                    Error::failed(format!(
                        "{origin} antwortete beim Abschluss der Anmeldung mit {status}. Verbinde noch einmal."
                    )),
                ))
            }
        }
        let tokens = response.read_all().ok().and_then(json).unwrap_or_default();
        let (Some(access), Some(refresh)) = (
            text(&tokens, "/access_token"),
            text(&tokens, "/refresh_token"),
        ) else {
            return Err((
                Page::Failed,
                Error::failed(format!(
                    "{origin} gab beim Abschluss der Anmeldung keine Tokens zurück. Verbinde noch einmal."
                )),
            ));
        };
        let failed = |e: Error| (Page::Failed, e);
        self.connect_with(origin, &refresh).map_err(failed)?;
        let access = Secret::new(access);
        self.keep_access(origin, &access);
        Ok(access)
    }

    /// The lock for the token and the connection. Taken only here and by the
    /// methods that call it; everything below them gets the `Held`.
    fn token_lock(&self) -> Result<Held, Error> {
        lock::acquire(
            &crate::config::dir(self.env.as_ref()).join("cloud.lock"),
            self.lock_wait,
        )
    }

    /// Keeps a new connection: the token in the store, the address in the
    /// config.
    fn connect_with(&self, origin: &str, refresh_token: &str) -> Result<(), Error> {
        let held = self.token_lock()?;
        self.store(&held, origin, refresh_token)?;
        self.remember(&held, origin)
    }

    /// Remembers `origin` as the cloud of this machine.
    fn remember(&self, _held: &Held, origin: &str) -> Result<(), Error> {
        let mut config = self.config();
        config.cloud = Some(CloudRef {
            origin: origin.to_string(),
        });
        config.save(self.env.as_ref()).map_err(|e| {
            Error::failed(format!("Die Konfiguration liess sich nicht speichern: {e}"))
        })
    }

    /// Whether and as whom this machine is connected. With a sign-in in the
    /// browser the cloud names the person and this machine (`GET /api/me`).
    pub fn cloud_status(&self) -> Result<CloudStatus, Error> {
        let Some(origin) = self.config().cloud.map(|c| c.origin) else {
            return Ok(CloudStatus::NotConnected);
        };
        Ok(match self.authorized_get(&origin, "/api/me", None)? {
            Authorized::Response(response) if response.status == 200 => {
                let me = response.read_all().ok().and_then(json).unwrap_or_default();
                connected_as(&origin, &me)
            }
            Authorized::Response(_) => CloudStatus::Connected {
                origin,
                credential: Some(Credential::App),
                person: None,
                device: None,
            },
            Authorized::NoAccess => CloudStatus::Connected {
                origin,
                credential: Some(Credential::Runner),
                person: None,
                device: None,
            },
            Authorized::Refused => CloudStatus::Expired {
                origin,
                reason: "Die Anmeldung ist abgelaufen. Verbinde den Rechner neu.".into(),
            },
            Authorized::Revoked => CloudStatus::Revoked {
                origin,
                reason: REVOKED.into(),
            },
            Authorized::Unreachable(reason) => CloudStatus::Unreachable { origin, reason },
        })
    }

    /// The status right after a sign-in in the browser, with the new access
    /// token: who, from `GET /api/me`. Without an answer it is still connected.
    fn connected(&self, origin: &str, access: Option<Secret>) -> CloudStatus {
        let me = access.and_then(|access| {
            let response = self.http.send(&self.me_request(origin, &access)).ok()?;
            (response.status == 200)
                .then(|| response.read_all().ok().and_then(json))
                .flatten()
        });
        match me {
            Some(me) => connected_as(origin, &me),
            None => CloudStatus::Connected {
                origin: origin.to_string(),
                credential: Some(Credential::App),
                person: None,
                device: None,
            },
        }
    }

    /// The answer of `GET /api/me`, when the cloud gives one.
    pub(crate) fn me(&self, origin: &str) -> Option<serde_json::Value> {
        match self.authorized_get(origin, "/api/me", None) {
            Ok(Authorized::Response(r)) if r.status == 200 => r.read_all().ok().and_then(json),
            _ => None,
        }
    }

    fn me_request(&self, origin: &str, access: &Secret) -> HttpRequest {
        HttpRequest::get(format!("{origin}/api/me"))
            .header("authorization", format!("Bearer {}", access.expose()))
            .header("accept", "application/json")
    }

    /// Forgets the connection: the token leaves the store, the address the
    /// config. The cloud is asked to end the device first. When it cannot be
    /// reached, or there is no token for it to ask with, this machine forgets
    /// the connection anyway and `note` says so; without a trace of a
    /// connection there is nothing to say.
    pub fn cloud_disconnect(&self) -> Result<Disconnected, Error> {
        let held = self.token_lock()?;
        let config_origin = self.config().cloud.map(|c| c.origin);
        let mut done = Disconnected {
            signed_out: false,
            note: None,
        };
        let read = self.stored_text(&held);
        let stored = read.as_ref().ok().and_then(|text| parse(text.as_ref()?));
        let own = |stored: &&Stored| Some(&stored.origin) == config_origin.as_ref();
        if let Some(stored) = stored.as_ref().filter(own) {
            let answer = self.http.send(
                &HttpRequest::post_json(
                    format!("{}/api/auth/sign_out", stored.origin),
                    &serde_json::json!({ "refresh_token": stored.refresh_token }),
                )
                .with_timeout(RENEW_TIMEOUT),
            );
            match answer {
                Ok(r) if (200..300).contains(&r.status) => done.signed_out = true,
                Ok(r) => {
                    done.note = Some(format!(
                        "Die Cloud antwortete beim Trennen mit {}. Auf diesem Rechner ist die Verbindung trotzdem vergessen. Steht der Laptop in deiner Cloud noch unter «Mein Konto», trenn ihn dort.",
                        r.status
                    ))
                }
                Err(_) => {
                    done.note = Some(
                        "Die Cloud war nicht erreichbar. Auf diesem Rechner ist die Verbindung trotzdem vergessen. In deiner Cloud steht der Laptop noch unter «Mein Konto», dort kannst du ihn trennen.".into(),
                    )
                }
            }
        } else {
            // Nobody was told: silence would pass for a sign-out.
            let elsewhere = stored.and_then(|stored| origin(&stored.origin).ok());
            done.note = match (&read, elsewhere) {
                (Ok(None), _) if config_origin.is_none() => None,
                (Err(_), _) => Some(
                    "Die gespeicherte Anmeldung liess sich nicht lesen, darum weiss die Cloud nichts vom Trennen. Auf diesem Rechner ist die Verbindung vergessen. In deiner Cloud steht der Laptop noch unter «Mein Konto», trenn ihn dort.".into(),
                ),
                (_, Some(elsewhere)) => Some(format!(
                    "Die gespeicherte Anmeldung gehört zu {elsewhere}, und damit ist dieser Rechner gerade nicht verbunden. Darum weiss die Cloud nichts vom Trennen. Auf diesem Rechner ist die Verbindung vergessen. Steht der Laptop unter {elsewhere} noch bei «Mein Konto», trenn ihn dort."
                )),
                _ => Some(
                    "Auf diesem Rechner lag keine brauchbare Anmeldung mehr, darum weiss die Cloud nichts vom Trennen. Die Verbindung ist hier vergessen. Steht der Laptop in deiner Cloud noch unter «Mein Konto», trenn ihn dort.".into(),
                ),
            };
        }
        // A token neither read nor deleted: why it could not be read says more.
        self.delete_token(&held)
            .map_err(|e| read.err().unwrap_or(e))?;
        self.forget_address(&held)?;
        Ok(done)
    }

    /// Token, address and access token gone.
    fn forget(&self, held: &Held) -> Result<(), Error> {
        self.delete_token(held)?;
        self.forget_address(held)
    }

    fn delete_token(&self, _held: &Held) -> Result<(), Error> {
        *self.access.lock().expect("access lock") = None;
        self.secrets.delete(SERVICE, ACCOUNT).map_err(Error::failed)
    }

    fn forget_address(&self, _held: &Held) -> Result<(), Error> {
        let mut config = self.config();
        config.cloud = None;
        config.save(self.env.as_ref()).map_err(|e| {
            Error::failed(format!("Die Konfiguration liess sich nicht speichern: {e}"))
        })
    }

    /// The ICMs of the cloud, read with the access token of a sign-in in the
    /// browser. A cloud that does not give the list answers an empty one with
    /// a hint that says why, not an error.
    pub fn cloud_icms(&self) -> Result<CloudIcms, Error> {
        let empty = |message: String| CloudIcms {
            icms: Vec::new(),
            hints: vec![Hint::new("cloud_icms", message)],
        };
        let Some(origin) = self.config().cloud.map(|c| c.origin) else {
            return Ok(empty(
                "Der Rechner ist nicht mit einer Cloud verbunden.".into(),
            ));
        };
        let response = match self.authorized_get(&origin, "/api/icms", Some("application/vnd.api+json"))? {
            Authorized::Response(response) => response,
            Authorized::NoAccess => {
                return Ok(empty(
                    "Dieser Rechner ist mit einem Code verbunden. So zeigt die Cloud ihm die Liste der Workspaces nicht. Verbinde ihn im Browser neu, dann erscheint sie hier. Oder wähle den Ordner deines Workspace auf diesem Rechner.".into(),
                ))
            }
            Authorized::Refused => {
                return Ok(empty("Die Anmeldung an der Cloud ist abgelaufen.".into()))
            }
            Authorized::Revoked => return Ok(empty(REVOKED.into())),
            Authorized::Unreachable(reason) => {
                return Ok(empty(format!(
                    "Die Cloud ist gerade nicht erreichbar: {reason}"
                )))
            }
        };
        match response.status {
            200 => {}
            401 | 403 => {
                return Ok(empty(
                    "Die Cloud zeigt diesem Rechner die Liste der Workspaces nicht. Wähle den Ordner, in dem dein Workspace liegt.".into(),
                ))
            }
            status => return Ok(empty(format!("Die Cloud antwortete auf die Liste der Workspaces mit {status}."))),
        }
        let body = response.read_all().ok().and_then(json).unwrap_or_default();
        let icms = body
            .get("data")
            .and_then(|d| d.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        Some(CloudIcm {
                            id: item.get("id")?.as_str()?.to_string(),
                            name: item.pointer("/attributes/name")?.as_str()?.to_string(),
                            remote_url: item
                                .pointer("/attributes/remote_url")
                                .and_then(|r| r.as_str())
                                .map(str::to_string),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(CloudIcms {
            icms,
            hints: Vec::new(),
        })
    }

    fn keep_access(&self, origin: &str, access: &Secret) {
        *self.access.lock().expect("access lock") = Some((origin.to_string(), access.clone()));
    }

    /// `GET <origin><path>` with the access token: the one in memory, else
    /// (or when the cloud turns it away) a renewed one, once.
    fn authorized_get(
        &self,
        origin: &str,
        path: &str,
        accept: Option<&str>,
    ) -> Result<Authorized, Error> {
        let get = |access: &Secret| {
            HttpRequest::get(format!("{origin}{path}"))
                .header("authorization", format!("Bearer {}", access.expose()))
                .header("accept", accept.unwrap_or("application/json"))
        };
        let held = self
            .access
            .lock()
            .expect("access lock")
            .clone()
            .filter(|(o, _)| o == origin)
            .map(|(_, access)| access);
        if let Some(access) = held {
            match self.http.send(&get(&access)) {
                Ok(response) if response.status != 401 => {
                    return Ok(Authorized::Response(response))
                }
                Ok(_) => {}
                Err(e) => return Ok(Authorized::Unreachable(e)),
            }
        }
        Ok(match self.refresh(origin)? {
            Refresh::Tokens(tokens) => match text(&tokens, "/access_token") {
                Some(access) => {
                    let access = Secret::new(access);
                    self.keep_access(origin, &access);
                    match self.http.send(&get(&access)) {
                        Ok(response) => Authorized::Response(response),
                        Err(e) => Authorized::Unreachable(e),
                    }
                }
                None => Authorized::NoAccess,
            },
            Refresh::Refused => Authorized::Refused,
            Refresh::Revoked => Authorized::Revoked,
            Refresh::Unreachable(reason) => Authorized::Unreachable(reason),
        })
    }

    fn stored(&self, held: &Held) -> Result<Option<Stored>, Error> {
        Ok(self.stored_text(held)?.as_ref().and_then(parse))
    }

    fn stored_text(&self, _held: &Held) -> Result<Option<Secret>, Error> {
        self.secrets.get(SERVICE, ACCOUNT).map_err(Error::failed)
    }

    fn store(&self, _held: &Held, origin: &str, refresh_token: &str) -> Result<(), Error> {
        let value = serde_json::to_string(&Stored {
            origin: origin.to_string(),
            refresh_token: refresh_token.to_string(),
        })
        .expect("serializes");
        self.secrets
            .set(SERVICE, ACCOUNT, &Secret::new(value))
            .map_err(Error::failed)
    }

    /// Renews the tokens at `origin`, only with a token that `origin` issued.
    /// The Hub replaces the refresh token on each renewal, so the new one is
    /// stored right away. Under the lock from the read to the store: a second
    /// renewal waits and then reads the new token.
    ///
    /// When no whole answer of the Hub arrives, it asks once more at once: the
    /// Hub may have replaced the token already, and takes the one before it only
    /// for a minute. A 502 or 504 counts as none: it comes from a proxy before
    /// the Hub. Any other whole answer, whatever it says, is asked for once.
    pub(crate) fn refresh(&self, origin: &str) -> Result<Refresh, Error> {
        let held = self.token_lock()?;
        let Some(stored) = self.stored(&held)? else {
            return Ok(Refresh::Refused);
        };
        *self.access.lock().expect("access lock") = None;
        if stored.origin != origin {
            // The config names another address than the one that issued the token.
            return Ok(Refresh::Refused);
        }
        let request = HttpRequest::post_json(
            format!("{origin}/api/auth/refresh"),
            &serde_json::json!({ "refresh_token": stored.refresh_token }),
        )
        .with_timeout(RENEW_TIMEOUT);
        let ask = || -> Result<(u16, Vec<u8>), String> {
            let response = self.http.send(&request)?;
            Ok((response.status, response.read_all()?))
        };
        let answer = match ask() {
            Err(_) | Ok((502 | 504, _)) => ask(),
            whole => whole,
        };
        let (status, body) = match answer {
            Ok(answer) => answer,
            Err(e) => return Ok(Refresh::Unreachable(e)),
        };
        match status {
            200 => {
                let tokens = json(body).unwrap_or_default();
                // The Hub replaces the token on each renewal: an answer without
                // a new one leaves this machine without a usable token.
                let Some(new) = tokens.get("refresh_token").and_then(|t| t.as_str()) else {
                    return Ok(Refresh::Unreachable(
                        "Die Cloud gab beim Erneuern kein neues Token zurück.".into(),
                    ));
                };
                self.store(&held, origin, new)?;
                Ok(Refresh::Tokens(tokens))
            }
            401 => {
                let body = json(body).unwrap_or_default();
                if body.get("error").and_then(|e| e.as_str()) == Some("revoked") {
                    self.forget(&held)?;
                    return Ok(Refresh::Revoked);
                }
                Ok(Refresh::Refused)
            }
            status => Ok(Refresh::Unreachable(format!(
                "Die Cloud antwortete mit {status}."
            ))),
        }
    }
}

/// `Connected` from the answer of `GET /api/me`.
fn connected_as(origin: &str, me: &serde_json::Value) -> CloudStatus {
    let person = match (text(me, "/name"), text(me, "/email")) {
        (Some(name), Some(email)) => Some(Person { name, email }),
        _ => None,
    };
    let device = match (
        text(me, "/device/id"),
        text(me, "/device/name"),
        text(me, "/device/kind"),
    ) {
        (Some(id), Some(name), Some(kind)) => Some(CloudDevice { id, name, kind }),
        _ => None,
    };
    let credential = match text(me, "/device/credential").as_deref() {
        Some("runner") => Some(Credential::Runner),
        _ => Some(Credential::App),
    };
    CloudStatus::Connected {
        origin: origin.to_string(),
        credential,
        person,
        device,
    }
}
