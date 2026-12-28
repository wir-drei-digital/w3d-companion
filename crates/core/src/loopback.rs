//! The callback of the sign-in at the cloud in the browser, as OAuth does it
//! for a native app (loopback redirect RFC 8252, PKCE with S256 RFC 7636).
//!
//! The app listens on 127.0.0.1 only and only while a sign-in waits. It takes
//! exactly one callback: `GET /callback` with one `code` and one `state` that
//! matches. Anything else gets a plain refusal and the wait goes on. No answer
//! repeats the code or `state`, and every page is static: no script, nothing
//! from outside, no referrer.
use crate::ports::Secret;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long the app waits for the callback. The Hub keeps the question
/// «Diesen Laptop verbinden?» open ten minutes (`HubWeb.ConnectDeviceController`,
/// `@lifetime 600`): in that time the person signs in, with her second factor,
/// and confirms. After it the Hub turns the confirmation away, so waiting
/// longer serves nothing. The code itself then lives two minutes, and the app
/// redeems it at once.
pub const CALLBACK_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// The most characters of the name the Hub keeps (`Hub.Auth.Loopback`).
const NAME_CHARS: usize = 80;
/// The most a request of the browser may have before its end of headers.
const MAX_REQUEST: usize = 8 * 1024;
/// How long one connection may take to send its request. A browser that
/// opens a connection ahead and sends nothing holds the wait no longer.
const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// How often the wait looks for a connection, the deadline and a cancel.
const TICK: Duration = Duration::from_millis(25);

/// Base64url without padding (RFC 4648, section 5).
pub fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        let chars = chunk.len() + 1;
        for i in 0..chars {
            out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// The S256 challenge of a verifier: base64url of its SHA-256.
pub fn challenge(verifier: &str) -> String {
    base64url(&Sha256::digest(verifier.as_bytes()))
}

/// 32 bytes from the random source of the system, as base64url (43
/// characters). For the verifier and for `state`, fresh for every attempt, and
/// for the boundary of a message with files.
pub fn random() -> Result<Secret, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(Secret::new(base64url(&bytes)))
}

/// Characters that change how text reads without showing: the marks of
/// direction, the joiners and spaces of width zero, the soft hyphen.
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{180E}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206F}'
        | '\u{FEFF}')
}

/// The name of this machine as the cloud shows it to the person: without
/// control or invisible characters, without the `.local` of the Mac, at most
/// 80 characters. `None` when nothing is left.
pub fn device_name(raw: &str) -> Option<String> {
    let clean: String = raw
        .chars()
        .filter(|&c| !c.is_control() && !invisible(c))
        .collect();
    let trimmed = clean.trim();
    let trimmed = match trimmed.len().checked_sub(".local".len()) {
        Some(at)
            if trimmed.is_char_boundary(at) && trimmed[at..].eq_ignore_ascii_case(".local") =>
        {
            &trimmed[..at]
        }
        _ => trimmed,
    };
    let name: String = trimmed.trim().chars().take(NAME_CHARS).collect();
    (!name.is_empty()).then_some(name)
}

/// A listener on 127.0.0.1, never on every address, on a free port the system
/// picks (always 1024 or above).
pub fn bind() -> std::io::Result<TcpListener> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
}

/// Equal in constant time for equal lengths. The length of `state` is no
/// secret, it stands in the address.
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// How the wait ended.
pub(crate) enum Outcome {
    /// The one valid callback, with its connection still open for the answer.
    Code(Secret, TcpStream),
    Cancelled,
    TimedOut,
    Broken(String),
}

/// Waits for the one valid callback, until `deadline` or `cancel`. Refuses
/// everything else on the way and goes on waiting.
pub(crate) fn wait(
    listener: &TcpListener,
    state: &Secret,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Outcome {
    if let Err(e) = listener.set_nonblocking(true) {
        return Outcome::Broken(e.to_string());
    }
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Outcome::Cancelled;
        }
        if Instant::now() >= deadline {
            return Outcome::TimedOut;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(code) = judge_connection(&stream, state) {
                    return Outcome::Code(code, stream);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(TICK),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // A connection that broke before it was taken is not the
            // listener's end.
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionAborted => {}
            Err(e) => return Outcome::Broken(e.to_string()),
        }
    }
}

/// Reads one request. The code of a valid callback, or `None` after a
/// refusal was sent.
fn judge_connection(stream: &TcpStream, state: &Secret) -> Option<Secret> {
    // An accepted connection inherits the non-blocking mode on some systems.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(READ_TIMEOUT));
    let mut reader = stream;
    let Some(head) = read_head(&mut reader) else {
        answer(stream, Page::Refused);
        return None;
    };
    match judge(&head, state) {
        Ok(code) => Some(code),
        Err(page) => {
            answer(stream, page);
            None
        }
    }
}

/// The request line and headers, up to the empty line.
fn read_head(stream: &mut impl Read) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        if head.len() > MAX_REQUEST {
            return None;
        }
        let n = stream.read(&mut byte).ok()?;
        if n == 0 {
            return None;
        }
        head.extend_from_slice(&byte[..n]);
    }
    String::from_utf8(head).ok()
}

/// The code of a valid callback, or the page that refuses the request.
fn judge(head: &str, state: &Secret) -> Result<Secret, Page> {
    let line = head.lines().next().unwrap_or_default();
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(_version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Page::Refused);
    };
    if !target.starts_with('/') {
        return Err(Page::Refused);
    }
    let url = url::Url::parse(&format!("http://127.0.0.1{target}")).map_err(|_| Page::Refused)?;
    if url.path() != "/callback" {
        return Err(Page::NotFound);
    }
    if method != "GET" {
        return Err(Page::WrongMethod);
    }
    let mut codes = Vec::new();
    let mut states = Vec::new();
    for (name, value) in url.query_pairs() {
        match name.as_ref() {
            "code" => codes.push(value.into_owned()),
            "state" => states.push(value.into_owned()),
            _ => {}
        }
    }
    match (codes.as_slice(), states.as_slice()) {
        ([code], [given])
            if !code.is_empty() && same(given.as_bytes(), state.expose().as_bytes()) =>
        {
            Ok(Secret::new(code.clone()))
        }
        _ => Err(Page::Refused),
    }
}

/// What the browser reads. Static text only; nothing of the request.
pub(crate) enum Page {
    /// Connected: back to the page of the cloud (`/connect/device`, without
    /// the code), which says the laptop is connected.
    Done {
        origin: String,
    },
    /// The cloud turned the code away.
    Rejected,
    /// The cloud could not be reached, or the token could not be kept.
    Failed,
    Refused,
    NotFound,
    WrongMethod,
}

fn html(sentence: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"de\"><head><meta charset=\"utf-8\"><title>w3d</title></head>\
         <body><p>{sentence}</p></body></html>\n"
    )
}

/// Answers and closes the connection.
pub(crate) fn answer(mut stream: &TcpStream, page: Page) {
    let (status, location, sentence) = match page {
        Page::Done { origin } => (
            "303 See Other",
            Some(format!("{origin}/connect/device")),
            "Dieser Rechner ist mit deiner Cloud verbunden. Du kannst dieses Fenster schliessen.",
        ),
        Page::Rejected => (
            "200 OK",
            None,
            "Die Cloud hat die Anmeldung abgelehnt. Starte sie in der App noch einmal. Du kannst dieses Fenster schliessen.",
        ),
        Page::Failed => (
            "200 OK",
            None,
            "Die Anmeldung liess sich nicht abschliessen. Die App sagt dir, warum. Du kannst dieses Fenster schliessen.",
        ),
        Page::Refused => (
            "400 Bad Request",
            None,
            "Hier wartet die App w3d auf die Rückmeldung deiner Cloud. Diese Anfrage gehört nicht dazu.",
        ),
        Page::NotFound => (
            "404 Not Found",
            None,
            "Hier wartet die App w3d auf die Rückmeldung deiner Cloud. Diese Anfrage gehört nicht dazu.",
        ),
        Page::WrongMethod => (
            "405 Method Not Allowed",
            None,
            "Hier wartet die App w3d auf die Rückmeldung deiner Cloud. Diese Anfrage gehört nicht dazu.",
        ),
    };
    let body = html(sentence);
    let mut head = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n",
        body.len()
    );
    if let Some(location) = location {
        head.push_str(&format!("Location: {location}\r\n"));
    }
    if status.starts_with("405") {
        head.push_str("Allow: GET\r\n");
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Write);
    // Read what the browser still sends, so the close does not reset the
    // connection before the answer arrived.
    let mut rest = [0u8; 512];
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    while matches!(stream.read(&mut rest), Ok(n) if n > 0) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_pads_nothing() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(b"foob"), "Zm9vYg");
    }

    #[test]
    fn same_compares_whole_values() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"ab"));
    }

    #[test]
    fn random_values_have_43_characters() {
        let a = random().unwrap();
        assert_eq!(a.expose().len(), 43);
        assert_ne!(a, random().unwrap());
    }
}
