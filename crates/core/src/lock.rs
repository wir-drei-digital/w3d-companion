//! One change of the sign-in at the cloud at a time, across processes: the
//! window, the terminal, and the helper git starts on each fetch and push.
//! The Hub replaces the refresh token on each renewal, so two renewals at once
//! could leave the dead one in the store. The lock is a file in the config
//! folder that holds nothing; the system frees it when its process ends.
use crate::Error;
use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;
use std::time::{Duration, Instant};

/// How long a call waits for another one that holds the lock. Longer than the
/// limits of both tries of a renewal together (`cloud::RENEW_TIMEOUT`); a slow
/// lookup of the name or an open prompt of the keychain can hold it longer.
pub const LOCK_WAIT: Duration = Duration::from_secs(45);

pub(crate) const BUSY: &str = "Ein anderes Programm erneuert gerade die Anmeldung an der Cloud, versuche es in einer Minute noch einmal.";

/// The lock, held until dropped. What reads or changes the token takes it as
/// an argument, so nothing does so without it and nothing locks twice.
pub(crate) struct Held(File);

impl Drop for Held {
    fn drop(&mut self) {
        // Said aloud, not left to the close: a program started meanwhile may
        // hold a copy of the open file for a moment.
        let _ = self.0.unlock();
    }
}

/// Opens the file of the lock, or makes it. A link is not followed, a named pipe
/// is not waited for, and nothing but a regular file is a lock.
fn open(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        libc::O_NOFOLLOW | libc::O_NONBLOCK,
    );
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("Sie ist keine gewöhnliche Datei."));
    }
    Ok(file)
}

/// Takes the lock at `path`, waiting at most `wait` for whoever holds it.
pub(crate) fn acquire(path: &Path, wait: Duration) -> Result<Held, Error> {
    let broken = |e: std::io::Error| {
        Error::failed(format!(
            "Die Datei {}, mit der w3d immer nur eine Anmeldung aufs Mal erneuert, lässt sich nicht öffnen: {e}",
            path.display()
        ))
    };
    if let Some(dir) = path.parent() {
        crate::config::check_dir(dir).map_err(Error::failed)?;
        crate::config::create_dir(dir).map_err(broken)?;
    }
    let file = open(path).map_err(broken)?;
    let deadline = Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Held(file)),
            Err(TryLockError::Error(e)) => return Err(broken(e)),
            Err(TryLockError::WouldBlock) if Instant::now() >= deadline => {
                return Err(Error::failed(BUSY))
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_one_waits_and_gives_up_with_a_sentence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("w3d").join("cloud.lock");
        let held = acquire(&path, Duration::ZERO).unwrap();
        let started = Instant::now();
        let Err(error) = acquire(&path, Duration::from_millis(100)) else {
            panic!("the lock was given twice")
        };
        assert_eq!(error.to_string(), BUSY);
        assert!(started.elapsed() >= Duration::from_millis(100));
        drop(held);
        drop(acquire(&path, Duration::ZERO).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"", "it holds nothing");
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_it_makes_is_only_for_this_user() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("config").join("w3d");
        let _held = acquire(&folder.join("cloud.lock"), Duration::ZERO).unwrap();
        let mode = std::fs::metadata(&folder).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_its_place_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cloud.lock");
        let target = dir.path().join("target");
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(acquire(&path, Duration::ZERO).is_err());
        assert!(!target.exists(), "nothing made at the end of the link");
        std::fs::write(&target, "x").unwrap();
        assert!(acquire(&path, Duration::ZERO).is_err());
    }

    /// Without O_NONBLOCK the open would wait for a reader for good, so it runs
    /// in a thread of its own with a limit.
    #[cfg(unix)]
    #[test]
    fn a_named_pipe_in_its_place_is_refused_at_once() {
        use std::os::unix::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cloud.lock");
        let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: `name` is a valid C string that lives through the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let refused = |path: &Path| {
            let path = path.to_path_buf();
            let (done, wait) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = done.send(acquire(&path, Duration::ZERO).is_err());
            });
            wait.recv_timeout(Duration::from_secs(10))
                .expect("it hangs at the pipe")
        };
        assert!(refused(&path));
        // With a reader at its other end the open succeeds, but it is no lock.
        let _reader = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .unwrap();
        assert!(refused(&path));
    }
}
