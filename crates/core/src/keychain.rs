//! The sign-in at the cloud in the keychain of the system: the macOS Keychain,
//! the Windows Credential Manager.
use crate::ports::{Secret, Secrets};

pub(crate) struct KeyringSecrets;

fn unreachable(e: keyring::Error) -> String {
    format!("Der Schlüsselbund ist nicht erreichbar: {e}")
}

impl Secrets for KeyringSecrets {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, String> {
        let entry = keyring::Entry::new(service, account).map_err(unreachable)?;
        match entry.get_password() {
            Ok(value) => Ok(Some(Secret::new(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(unreachable(e)),
        }
    }

    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), String> {
        keyring::Entry::new(service, account)
            .and_then(|entry| entry.set_password(value.expose()))
            .map_err(unreachable)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(service, account).map_err(unreachable)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(unreachable(e)),
        }
    }
}
