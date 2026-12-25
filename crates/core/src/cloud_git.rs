//! The git of the connected cloud. `https://cloud.example.com` serves its ICMs
//! at `https://git.cloud.example.com/<icm>.git`, always without a port. Only
//! there does git get the token of the app; every other server is the person's
//! own affair.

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
