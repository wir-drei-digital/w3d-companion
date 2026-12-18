//! A release on GitHub: which file fits this system, its checksum, the download
//! over HTTPS from GitHub hosts only, and unpacking exactly one program.
use crate::ports::{Http, HttpRequest, HttpResponse, Os};
use semver::Version;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Component, Path};

/// Hosts a release download may touch. `github.com` answers
/// `/releases/download/...` with a redirect to its storage for release files:
/// `objects.githubusercontent.com` (the long-standing host) and
/// `release-assets.githubusercontent.com` (used for release assets since 2025).
/// Any other host on the way ends the download.
pub const ALLOWED_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

const MAX_REDIRECTS: usize = 5;

/// The most a release file may have; a larger download is stopped.
pub const MAX_DOWNLOAD: u64 = 256 * 1024 * 1024;
/// The most the program in an archive may have once unpacked.
pub const MAX_PROGRAM: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    TarGz,
    Zip,
}

/// `<project>_<version>_<os>_<arch>.tar.gz`, on Windows `.zip`.
pub fn asset_name(project: &str, version: &Version, os: Os, arch: &str) -> (String, ArchiveKind) {
    let kind = if os == Os::Windows {
        ArchiveKind::Zip
    } else {
        ArchiveKind::TarGz
    };
    let ext = match kind {
        ArchiveKind::TarGz => "tar.gz",
        ArchiveKind::Zip => "zip",
    };
    (
        format!("{project}_{version}_{}_{arch}.{ext}", os.release_name()),
        kind,
    )
}

pub fn download_url(repo: &str, version: &Version, file: &str) -> String {
    format!("https://github.com/{repo}/releases/download/v{version}/{file}")
}

/// The SHA-256 of exactly this file in `checksums.txt`. A file with a similar
/// name (`m365-proxyonly_...` next to `m365_...`) never counts. `Ok(None)`
/// when the file is not listed; `Err` when it is listed twice with different
/// sums.
pub fn expected_sum(checksums: &str, file: &str) -> Result<Option<String>, String> {
    let mut found: Option<String> = None;
    for line in checksums.lines() {
        let mut parts = line.split_whitespace();
        let (Some(sum), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        let name = name.trim_start_matches('*');
        if name != file || parts.next().is_some() || sum.len() != 64 {
            continue;
        }
        let sum = sum.to_ascii_lowercase();
        match &found {
            Some(earlier) if *earlier != sum => {
                return Err(format!(
                    "checksums.txt nennt für {file} zwei verschiedene Prüfsummen."
                ))
            }
            _ => found = Some(sum),
        }
    }
    Ok(found)
}

fn allowed(url: &url::Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|h| ALLOWED_HOSTS.contains(&h))
}

/// GET with redirects, every hop checked against `ALLOWED_HOSTS`.
pub fn fetch(http: &dyn Http, start: &str) -> Result<HttpResponse, String> {
    let mut current =
        url::Url::parse(start).map_err(|e| format!("{start} ist keine Adresse: {e}"))?;
    for _ in 0..=MAX_REDIRECTS {
        if !allowed(&current) {
            return Err(format!(
                "Die Adresse {} liegt nicht bei GitHub, der Download wurde abgebrochen.",
                current.origin().ascii_serialization()
            ));
        }
        let response = http.send(&HttpRequest::get(current.as_str()))?;
        match response.status {
            200 => return Ok(response),
            300..=399 => {
                let location = response
                    .location
                    .ok_or_else(|| format!("GitHub leitet {current} ohne Ziel weiter."))?;
                current = current.join(&location).map_err(|e| {
                    format!("Die Weiterleitung nach {location} ist keine Adresse: {e}")
                })?;
            }
            404 => return Err(format!("{current} gibt es nicht (404).")),
            status => return Err(format!("GitHub antwortete auf {current} mit {status}.")),
        }
    }
    Err(format!("Zu viele Weiterleitungen ab {start}."))
}

/// Streams the body into `dest` and returns its SHA-256 in hex. More than
/// `MAX_DOWNLOAD` bytes stop the download.
pub fn download_to(response: HttpResponse, dest: &Path) -> Result<String, String> {
    download_limited(response, dest, MAX_DOWNLOAD)
}

fn download_limited(response: HttpResponse, dest: &Path, limit: u64) -> Result<String, String> {
    let mut body = response.body;
    let mut file = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = body
            .read(&mut buf)
            .map_err(|e| format!("Der Download brach ab: {e}"))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > limit {
            return Err(format!(
                "Die Datei ist grösser als {} MB, der Download wurde abgebrochen.",
                limit / 1024 / 1024
            ));
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok(hex::encode(hasher.finalize()))
}

/// A path inside an archive that stays inside: no `..`, no root, no drive.
fn safe(name: &str) -> bool {
    let normal = name.replace('\\', "/");
    let path = Path::new(&normal);
    !normal.starts_with('/')
        && !normal.contains(':')
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn file_name_of(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

fn outside(name: &str) -> String {
    format!("Das Archiv enthält einen Pfad nach ausserhalb ({name}) und wird nicht entpackt.")
}

/// Writes the one file called `program` from the archive to `dest`. Every entry
/// is checked; one that points outside refuses the whole archive.
pub fn extract(
    archive: &Path,
    kind: ArchiveKind,
    program: &str,
    dest: &Path,
) -> Result<(), String> {
    let data = match kind {
        ArchiveKind::TarGz => extract_tar(archive, program)?,
        ArchiveKind::Zip => extract_zip(archive, program)?,
    };
    let data = data.ok_or_else(|| format!("Das Archiv enthält kein Programm {program}."))?;
    std::fs::write(dest, data).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn extract_tar(archive: &Path, program: &str) -> Result<Option<Vec<u8>>, String> {
    let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    let mut found = None;
    let broken = |e: std::io::Error| format!("Das Archiv ist beschädigt: {e}");
    for entry in tar.entries().map_err(broken)? {
        let mut entry = entry.map_err(broken)?;
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        if !safe(&name) {
            return Err(outside(&name));
        }
        if let Some(link) = entry.link_name_bytes() {
            let link = String::from_utf8_lossy(&link).into_owned();
            if !safe(&link) {
                return Err(outside(&link));
            }
        }
        if entry.header().entry_type().is_file() && file_name_of(&name) == program {
            if found.is_some() {
                return Err(format!("Das Archiv enthält {program} mehr als einmal."));
            }
            found = Some(read_limited(&mut entry, program).map_err(broken)?);
        }
    }
    Ok(found)
}

/// The unpacked program, at most `MAX_PROGRAM` bytes.
fn read_limited(entry: &mut impl Read, program: &str) -> std::io::Result<Vec<u8>> {
    let mut data = Vec::new();
    entry.take(MAX_PROGRAM + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_PROGRAM {
        return Err(std::io::Error::other(format!(
            "{program} ist entpackt grösser als {} MB",
            MAX_PROGRAM / 1024 / 1024
        )));
    }
    Ok(data)
}

/// Reads the zip with the `zip` crate. Every entry is checked before anything
/// is taken; the checksum of the whole archive is checked before.
fn extract_zip(archive: &Path, program: &str) -> Result<Option<Vec<u8>>, String> {
    let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let broken = |e: &dyn std::fmt::Display| format!("Das Zip-Archiv ist beschädigt: {e}");
    let mut zip = zip::ZipArchive::new(file).map_err(|e| broken(&e))?;
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(|e| broken(&e))?;
        let name = String::from_utf8_lossy(entry.name_raw()).into_owned();
        if !safe(&name) || entry.enclosed_name().is_none() {
            return Err(outside(&name));
        }
    }
    let mut found = None;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| broken(&e))?;
        let name = String::from_utf8_lossy(entry.name_raw()).into_owned();
        if !entry.is_file() || entry.is_symlink() || file_name_of(&name) != program {
            continue;
        }
        if found.is_some() {
            return Err(format!("Das Archiv enthält {program} mehr als einmal."));
        }
        found = Some(read_limited(&mut entry, program).map_err(|e| broken(&e))?);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_past_its_limit_stops() {
        let dir = tempfile::tempdir().unwrap();
        let response = HttpResponse {
            status: 200,
            location: None,
            body: Box::new(std::io::repeat(0).take(3 * 1024 * 1024)),
        };
        let err = download_limited(response, &dir.path().join("f"), 2 * 1024 * 1024).unwrap_err();
        assert!(err.contains("grösser als 2 MB"), "{err}");
    }

    #[test]
    fn a_program_past_its_limit_is_refused() {
        let mut big = std::io::repeat(0).take(MAX_PROGRAM + 10);
        let err = read_limited(&mut big, "m365").unwrap_err().to_string();
        assert!(err.contains("m365"), "{err}");
    }
}
