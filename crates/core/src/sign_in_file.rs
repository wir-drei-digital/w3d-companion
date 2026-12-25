//! The sign-in at the cloud on Linux: one file beside the config that only
//! this user can read. Not the keychain of the desktop, since a server has
//! none, and no encryption, since the key would lie beside it. Whoever is root
//! or runs programs as this user can read the file.
//!
//! Every call runs under the lock of `lock.rs`, so there is one writer at a
//! time and the new file can have a fixed name: it holds a token, and both the
//! next write and a delete clear one that was left behind.
use crate::cloud::{ACCOUNT, SERVICE};
use crate::ports::{Secret, Secrets};
use std::fs::{File, Metadata, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

const FILE: &str = "sign-in.json";
const NEW: &str = "sign-in.json.new";

/// Far more than an address and a token.
const MAX_SIZE: u64 = 64 * 1024;

pub(crate) struct SignInFile {
    dir: PathBuf,
    /// Whose file and folder it has to be.
    user: u32,
}

impl SignInFile {
    /// The store in `dir`, the folder of `config::dir`.
    pub(crate) fn new(dir: PathBuf) -> Self {
        SignInFile {
            dir,
            // SAFETY: geteuid takes nothing, touches no memory and never fails.
            user: unsafe { libc::geteuid() },
        }
    }

    /// The file, for the one entry it holds.
    fn file(&self, service: &str, account: &str) -> Result<PathBuf, String> {
        if (service, account) != (SERVICE, ACCOUNT) {
            return Err("w3d speichert hier nur die Anmeldung an der Cloud.".into());
        }
        crate::config::check_dir(&self.dir)?;
        Ok(self.dir.join(FILE))
    }

    /// The folder, open, and from here on only for this user.
    fn own_folder(&self) -> Result<File, String> {
        let failed = |e: std::io::Error| {
            format!(
                "Der Ordner {} für deine Anmeldung lässt sich nicht benutzen: {e}",
                self.dir.display()
            )
        };
        crate::config::create_dir(&self.dir).map_err(failed)?;
        let folder = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(&self.dir)
            .map_err(failed)?;
        let meta = folder.metadata().map_err(failed)?;
        if meta.uid() != self.user {
            return Err(format!(
                "Der Ordner {} gehört einem anderen Benutzer, darum speichert w3d deine Anmeldung nicht darin. Ruf w3d als dieser Benutzer auf oder übernimm den Ordner.",
                self.dir.display()
            ));
        }
        if meta.mode() & 0o077 != 0 {
            folder
                .set_permissions(std::fs::Permissions::from_mode(0o700))
                .map_err(failed)?;
        }
        Ok(folder)
    }
}

/// A new file nobody else can open, not even before something stands in it.
fn create(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// Removes the file or link at `path`; one that is not there is gone already.
fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// What speaks against the open file, if anything does.
fn file_fault(meta: &Metadata, user: u32) -> Option<&'static str> {
    if meta.is_dir() {
        // The one thing a disconnect does not delete.
        Some("Sie ist ein Ordner, lösche ihn zuerst")
    } else if !meta.is_file() {
        Some("Sie ist keine gewöhnliche Datei")
    } else if meta.uid() != user {
        Some("Sie gehört einem anderen Benutzer")
    } else if meta.mode() & 0o077 != 0 {
        Some("Andere Benutzer dürfen sie lesen oder ändern")
    } else if meta.len() > MAX_SIZE {
        Some("Sie ist zu gross")
    } else {
        None
    }
}

/// What speaks against the folder of the file: whoever may write in it could
/// put another file in its place. It has to be this user's, as for a write: a
/// renewal that reads the token has to be able to store the new one.
fn folder_fault(meta: &Metadata, user: u32) -> Option<&'static str> {
    if meta.uid() != user {
        Some("Ihr Ordner gehört einem anderen Benutzer, übernimm ihn zuerst")
    } else if meta.mode() & 0o022 != 0 {
        Some("In ihrem Ordner dürfen andere Benutzer schreiben")
    } else {
        None
    }
}

impl Secrets for SignInFile {
    /// Opens the file once and judges what it opened, not the path. Nothing is
    /// repaired: a file others could read may be known to them already.
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, String> {
        let path = self.file(service, account)?;
        // Never with what stands in the file. It leads to the disconnect, not
        // just to a delete: that also says that the cloud still knows this
        // machine.
        let refused = |why: &str| {
            format!(
                "w3d liest die gespeicherte Anmeldung {} nicht: {why}. Trenn diesen Rechner mit «w3d cloud disconnect» und verbinde ihn dann neu mit: w3d cloud connect <adresse>",
                path.display()
            )
        };
        let unreadable = |e: std::io::Error| refused(&format!("Sie lässt sich nicht lesen ({e})"));
        // O_NONBLOCK: a named pipe opens at once instead of waiting for its
        // other end. std sets O_CLOEXEC itself.
        let opened = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path);
        let file = match opened {
            Ok(file) => file,
            // Before the folder is judged: without a sign-in a folder of an
            // older version that others may write in is no trouble yet.
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                return Err(refused("Sie ist ein Link"))
            }
            Err(e) => return Err(unreadable(e)),
        };
        if let Some(why) = file_fault(&file.metadata().map_err(unreadable)?, self.user) {
            return Err(refused(why));
        }
        let folder = std::fs::metadata(&self.dir).map_err(unreadable)?;
        if let Some(why) = folder_fault(&folder, self.user) {
            return Err(refused(why));
        }
        let mut bytes = Vec::new();
        file.take(MAX_SIZE)
            .read_to_end(&mut bytes)
            .map_err(unreadable)?;
        match String::from_utf8(bytes) {
            Ok(text) => Ok(Some(Secret::new(text))),
            Err(_) => Err(refused("Sie ist beschädigt")),
        }
    }

    /// Writes a new file and puts it in the place of the old one, which stays
    /// whole until then. Whatever lay there is replaced, a link not followed.
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), String> {
        let path = self.file(service, account)?;
        let folder = self.own_folder()?;
        let new = self.dir.join(NEW);
        let written = remove(&new)
            .and_then(|()| create(&new))
            .and_then(|mut file| {
                file.write_all(value.expose().as_bytes())?;
                file.sync_all()
            })
            .and_then(|()| std::fs::rename(&new, &path));
        if let Err(e) = written {
            let _ = remove(&new);
            return Err(format!(
                "Deine Anmeldung liess sich nicht in {} speichern: {e}",
                path.display()
            ));
        }
        // The sign-in is in its place; a file system that cannot sync a folder
        // is no reason to call it lost.
        let _ = folder.sync_all();
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        let path = self.file(service, account)?;
        // Both, also when the first one does not go.
        let gone = [remove(&path), remove(&self.dir.join(NEW))];
        gone.into_iter().collect::<Result<(), _>>().map_err(|e| {
            format!(
                "Die gespeicherte Anmeldung {} liess sich nicht löschen: {e}",
                path.display()
            )
        })
    }

    fn place(&self) -> Option<String> {
        Some(format!(
            "Deine Anmeldung liegt in der Datei {}. Ausser root kann nur dein Benutzer sie lesen.",
            self.dir.join(FILE).display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const OLD: &str = r#"{"origin":"https://cloud.example.com","refresh_token":"refresh-old"}"#;
    const TOKEN: &str = r#"{"origin":"https://cloud.example.com","refresh_token":"refresh-new"}"#;

    /// A store in a temporary folder that does not exist yet.
    fn store() -> (tempfile::TempDir, SignInFile) {
        let home = tempfile::tempdir().unwrap();
        let store = SignInFile::new(home.path().join("config").join("w3d"));
        (home, store)
    }

    fn get(store: &SignInFile) -> Result<Option<String>, String> {
        let value = store.get(SERVICE, ACCOUNT)?;
        Ok(value.map(|secret| secret.expose().to_string()))
    }

    fn set(store: &SignInFile, value: &str) -> Result<(), String> {
        store.set(SERVICE, ACCOUNT, &Secret::new(value))
    }

    fn delete(store: &SignInFile) -> Result<(), String> {
        store.delete(SERVICE, ACCOUNT)
    }

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path).unwrap().mode() & 0o777
    }

    fn chmod(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// The names in the folder, sorted.
    fn names(store: &SignInFile) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&store.dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// The sentence of a refused read: it names the file and what to do, and
    /// holds nothing of the content. What it says works: only a folder in the
    /// place of the file outlasts the delete of a disconnect.
    fn refused(store: &SignInFile, why: &str) {
        let error = get(store).unwrap_err();
        let file = store.dir.join(FILE).display().to_string();
        assert!(error.contains(&file), "{error}");
        assert!(error.contains(why), "{why}: {error}");
        let steps = ["w3d cloud disconnect", "w3d cloud connect"].map(|step| error.find(step));
        assert!(steps[0].is_some() && steps[0] < steps[1], "{error}");
        assert!(!error.contains("refresh"), "{error}");
    }

    #[test]
    fn what_was_written_reads_back_and_only_this_user_gets_at_it() {
        let (_home, store) = store();
        set(&store, OLD).unwrap();
        assert_eq!(mode(&store.dir), 0o700);
        assert_eq!(mode(&store.dir.join(FILE)), 0o600);
        assert_eq!(names(&store), [FILE], "nothing left beside it");
        assert_eq!(get(&store).unwrap().as_deref(), Some(OLD));

        set(&store, TOKEN).unwrap();
        assert_eq!(mode(&store.dir.join(FILE)), 0o600);
        assert_eq!(names(&store), [FILE]);
        assert_eq!(get(&store).unwrap().as_deref(), Some(TOKEN));
    }

    #[test]
    fn the_new_file_is_closed_to_others_before_anything_stands_in_it() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(NEW);
        let file = create(&path).unwrap();
        let meta = file.metadata().unwrap();
        assert_eq!((meta.mode() & 0o777, meta.len()), (0o600, 0));
        // And it is always a new one: neither a file nor a link gives way.
        assert!(create(&path).is_err());
        let link = home.path().join("link");
        symlink(home.path().join("elsewhere"), &link).unwrap();
        assert!(create(&link).is_err());
        assert!(!home.path().join("elsewhere").exists());
    }

    #[test]
    fn the_folder_of_an_older_version_is_narrowed_before_the_token_is_written() {
        for old in [0o755, 0o775, 0o777] {
            let (_home, store) = store();
            std::fs::create_dir_all(&store.dir).unwrap();
            chmod(&store.dir, old);
            // A folder in the place of the new file stops the write halfway.
            let block = store.dir.join(NEW);
            std::fs::create_dir(&block).unwrap();
            let error = set(&store, TOKEN).unwrap_err();
            assert!(!error.contains("refresh"), "{error}");
            assert_eq!(mode(&store.dir), 0o700, "narrowed first");
            assert_eq!(names(&store), [NEW]);

            std::fs::remove_dir(&block).unwrap();
            set(&store, TOKEN).unwrap();
            assert_eq!(get(&store).unwrap().as_deref(), Some(TOKEN));
        }
    }

    #[test]
    fn without_a_sign_in_nothing_is_refused() {
        let (_home, store) = store();
        assert_eq!(get(&store), Ok(None), "no folder yet");
        std::fs::create_dir_all(&store.dir).unwrap();
        chmod(&store.dir, 0o775);
        assert_eq!(get(&store), Ok(None));
        assert_eq!(mode(&store.dir), 0o775, "reading repairs nothing");
    }

    #[test]
    fn a_file_others_get_at_is_refused_until_a_new_connection_replaces_it() {
        for wide in [0o640, 0o604, 0o620, 0o602, 0o610, 0o644, 0o666] {
            let (_home, store) = store();
            set(&store, OLD).unwrap();
            chmod(&store.dir.join(FILE), wide);
            refused(&store, "Andere Benutzer dürfen sie lesen oder ändern");
            assert_eq!(mode(&store.dir.join(FILE)), wide, "no silent repair");

            set(&store, TOKEN).unwrap();
            assert_eq!(mode(&store.dir.join(FILE)), 0o600);
            assert_eq!(get(&store).unwrap().as_deref(), Some(TOKEN));
        }
    }

    #[test]
    fn a_folder_others_may_write_in_is_refused_until_a_new_connection() {
        for wide in [0o720, 0o702, 0o775, 0o777] {
            let (_home, store) = store();
            set(&store, OLD).unwrap();
            chmod(&store.dir, wide);
            refused(&store, "In ihrem Ordner dürfen andere Benutzer schreiben");
            set(&store, TOKEN).unwrap();
            assert_eq!(get(&store).unwrap().as_deref(), Some(TOKEN));
        }
        // Others who may only look into the folder change nothing in it.
        let (_home, store) = store();
        set(&store, OLD).unwrap();
        chmod(&store.dir, 0o755);
        assert_eq!(get(&store).unwrap().as_deref(), Some(OLD));
    }

    #[test]
    fn a_link_is_neither_read_nor_written_through() {
        for dangling in [false, true] {
            let (home, store) = store();
            set(&store, OLD).unwrap();
            let target = home.path().join("target");
            let link = store.dir.join(FILE);
            if dangling {
                std::fs::remove_file(&link).unwrap();
            } else {
                // A file that would pass, were it not for the link.
                std::fs::rename(&link, &target).unwrap();
            }
            symlink(&target, &link).unwrap();
            refused(&store, "Sie ist ein Link");

            set(&store, TOKEN).unwrap();
            assert!(std::fs::symlink_metadata(&link).unwrap().is_file());
            assert_eq!(get(&store).unwrap().as_deref(), Some(TOKEN));
            let kept = std::fs::read_to_string(&target).ok();
            assert_eq!(kept.as_deref(), (!dangling).then_some(OLD));
        }
    }

    #[test]
    fn a_folder_in_its_place_is_refused_and_a_write_leaves_no_token_behind() {
        let (_home, store) = store();
        std::fs::create_dir_all(store.dir.join(FILE)).unwrap();
        refused(&store, "Sie ist ein Ordner, lösche ihn zuerst");
        // The new file is written, but cannot take the place.
        let error = set(&store, TOKEN).unwrap_err();
        assert!(!error.contains("refresh"), "{error}");
        assert_eq!(names(&store), [FILE], "the new file is gone again");
        assert!(delete(&store).is_err());
    }

    /// Without O_NONBLOCK the open would wait for a writer for good, so it runs
    /// in a thread of its own with a limit.
    #[test]
    fn a_named_pipe_is_refused_at_once() {
        let (_home, store) = store();
        std::fs::create_dir_all(&store.dir).unwrap();
        let pipe = store.dir.join(FILE);
        let name = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
        // SAFETY: `name` is a valid C string that lives through the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let error = get(&store).unwrap_err();
            delete(&store).unwrap();
            let _ = done.send(error);
        });
        let error = wait
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("it hangs at the pipe");
        assert!(error.contains("keine gewöhnliche Datei"), "{error}");
        assert!(!pipe.exists());
    }

    #[test]
    fn a_file_too_large_or_not_text_is_refused() {
        let (_home, store) = store();
        let largest = "x".repeat(MAX_SIZE as usize);
        set(&store, &largest).unwrap();
        assert_eq!(get(&store).unwrap(), Some(largest.clone()));
        set(&store, &format!("{largest}x")).unwrap();
        refused(&store, "Sie ist zu gross");
        // Written into the file as it is, so its mode stays 0600.
        std::fs::write(store.dir.join(FILE), b"refresh-\xff").unwrap();
        refused(&store, "Sie ist beschädigt");
    }

    /// A store that takes the files of the test for those of someone else.
    #[test]
    fn what_belongs_to_someone_else_is_neither_read_nor_used() {
        let (home, mut store) = store();
        set(&store, OLD).unwrap();
        chmod(&store.dir, 0o755);
        store.user += 1;
        refused(&store, "Sie gehört einem anderen Benutzer");
        let error = set(&store, TOKEN).unwrap_err();
        assert!(error.contains("gehört einem anderen Benutzer"), "{error}");
        assert_eq!(mode(&store.dir), 0o755, "not ours to narrow");
        assert_eq!(names(&store), [FILE]);
        let kept = std::fs::read_to_string(store.dir.join(FILE)).unwrap();
        assert_eq!(kept, OLD);

        // The folder: only this user's, not even root's.
        let own = std::fs::metadata(home.path()).unwrap();
        assert_eq!(folder_fault(&own, own.uid()), None);
        let why = "Ihr Ordner gehört einem anderen Benutzer, übernimm ihn zuerst";
        assert_eq!(folder_fault(&own, own.uid() + 1), Some(why));
        let root = std::fs::metadata("/").unwrap();
        assert_eq!(folder_fault(&root, root.uid() + 1), Some(why));
    }

    #[test]
    fn when_a_write_fails_the_old_sign_in_stays() {
        let (_home, store) = store();
        set(&store, OLD).unwrap();
        std::fs::create_dir(store.dir.join(NEW)).unwrap();
        let error = set(&store, TOKEN).unwrap_err();
        assert!(!error.contains("refresh"), "{error}");
        assert_eq!(get(&store).unwrap().as_deref(), Some(OLD));
    }

    #[test]
    fn a_new_file_left_behind_goes_with_the_next_write_and_with_a_delete() {
        let (home, store) = store();
        set(&store, OLD).unwrap();
        let left = store.dir.join(NEW);
        // As after a crash, and as a link someone put there.
        std::fs::write(&left, TOKEN).unwrap();
        set(&store, TOKEN).unwrap();
        assert_eq!(names(&store), [FILE]);
        let target = home.path().join("target");
        std::fs::write(&target, "untouched").unwrap();
        symlink(&target, &left).unwrap();
        set(&store, TOKEN).unwrap();
        assert_eq!(names(&store), [FILE]);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "untouched");

        std::fs::write(&left, TOKEN).unwrap();
        delete(&store).unwrap();
        assert!(names(&store).is_empty());
        // Also when only the new one lies there.
        std::fs::write(&left, TOKEN).unwrap();
        delete(&store).unwrap();
        assert!(names(&store).is_empty());
    }

    #[test]
    fn delete_takes_what_read_refuses_and_a_second_one_is_calm() {
        type Spoil = fn(&SignInFile, &Path);
        let cases: [(&str, Spoil); 7] = [
            ("open to others", |_, file| chmod(file, 0o644)),
            ("in an open folder", |store, _| chmod(&store.dir, 0o777)),
            ("not to be opened", |_, file| chmod(file, 0o000)),
            ("too large", |_, file| {
                std::fs::write(file, "x".repeat(MAX_SIZE as usize + 1)).unwrap()
            }),
            ("not text", |_, file| std::fs::write(file, b"\xff").unwrap()),
            ("a link", |store, file| {
                std::fs::rename(file, store.dir.join("target")).unwrap();
                symlink(store.dir.join("target"), file).unwrap();
            }),
            ("a link to nowhere", |store, file| {
                std::fs::remove_file(file).unwrap();
                symlink(store.dir.join("nowhere"), file).unwrap();
            }),
        ];
        for (what, spoil) in cases {
            let (_home, store) = store();
            delete(&store).unwrap();
            set(&store, OLD).unwrap();
            let file = store.dir.join(FILE);
            spoil(&store, &file);
            // Root opens every file.
            if what != "not to be opened" || store.user != 0 {
                assert!(get(&store).is_err(), "{what}");
            }
            delete(&store).unwrap();
            assert!(std::fs::symlink_metadata(&file).is_err(), "{what}");
            delete(&store).unwrap();
            assert_eq!(get(&store), Ok(None), "{what}");
        }
    }

    /// Whoever holds the file of an earlier new sign-in open, or a second name
    /// for it, sees nothing of the next one.
    #[test]
    fn a_write_takes_a_file_of_its_own_and_not_the_one_left_behind() {
        let (home, store) = store();
        set(&store, OLD).unwrap();
        let left = store.dir.join(NEW);
        std::fs::write(&left, "left behind").unwrap();
        chmod(&left, 0o644);
        let second = home.path().join("second-name");
        std::fs::hard_link(&left, &second).unwrap();
        set(&store, TOKEN).unwrap();
        assert_eq!(mode(&store.dir.join(FILE)), 0o600);
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "left behind");
        assert_eq!(names(&store), [FILE]);
    }

    #[test]
    fn without_a_home_every_call_is_refused() {
        let store = SignInFile::new("w3d-test-of-a-relative-path/w3d".into());
        let errors = [
            get(&store).unwrap_err(),
            set(&store, TOKEN).unwrap_err(),
            delete(&store).unwrap_err(),
        ];
        for error in errors {
            assert!(error.contains("HOME"), "{error}");
            assert!(!error.contains("refresh"), "{error}");
        }
        assert!(!Path::new("w3d-test-of-a-relative-path").exists());
    }

    #[test]
    fn it_holds_the_sign_in_at_the_cloud_and_nothing_else() {
        let (_home, store) = store();
        for (service, account) in [(SERVICE, "other"), ("other", ACCOUNT)] {
            let secret = Secret::new(TOKEN);
            assert!(store.set(service, account, &secret).is_err());
            assert!(store.get(service, account).is_err());
            assert!(store.delete(service, account).is_err());
        }
        assert!(!store.dir.exists());
    }

    #[test]
    fn it_says_where_the_sign_in_lies_and_who_can_read_it() {
        let (_home, store) = store();
        let place = store.place().unwrap();
        let file = store.dir.join(FILE).display().to_string();
        assert!(place.contains(&file), "{place}");
        assert!(place.contains("nur dein Benutzer"), "{place}");
    }
}
