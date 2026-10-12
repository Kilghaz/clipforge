//! Secrets in the OS credential store (macOS Keychain, Windows Credential
//! Manager), ADR-0019.
//!
//! The only secret today is the user's ElevenLabs API key. It never goes into
//! the settings file or a project file. Callers hold a [`SecretStore`] so the
//! app's view models can be tested with [`MemoryStore`] instead of the real
//! keychain.

use std::fmt;
use std::sync::Mutex;

/// Service name under which ClipForge files its credentials.
pub const SERVICE: &str = "ClipForge";
/// Account name of the ElevenLabs API key.
pub const ELEVENLABS_ACCOUNT: &str = "elevenlabs-api-key";

/// Why the credential store could not be used.
#[derive(Debug, thiserror::Error)]
pub enum KeychainError {
    /// The OS store is missing, locked or refused access.
    #[error("credential store unavailable: {0}")]
    Unavailable(String),
}

/// One secret: read, replace or remove it.
pub trait SecretStore: Send + Sync + fmt::Debug {
    /// The stored secret, `None` if none is stored.
    fn get(&self) -> Result<Option<String>, KeychainError>;
    /// Stores `secret`, replacing any previous one.
    fn set(&self, secret: &str) -> Result<(), KeychainError>;
    /// Removes the secret. Removing a missing secret is not an error.
    fn delete(&self) -> Result<(), KeychainError>;
}

/// A secret in the OS credential store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OsKeychain {
    service: String,
    account: String,
}

impl OsKeychain {
    #[must_use]
    pub fn new(service: &str, account: &str) -> Self {
        OsKeychain {
            service: service.to_owned(),
            account: account.to_owned(),
        }
    }

    /// The ElevenLabs API key entry.
    #[must_use]
    pub fn elevenlabs_key() -> Self {
        OsKeychain::new(SERVICE, ELEVENLABS_ACCOUNT)
    }

    fn entry(&self) -> Result<keyring::Entry, KeychainError> {
        keyring::Entry::new(&self.service, &self.account).map_err(unavailable)
    }
}

fn unavailable(e: keyring::Error) -> KeychainError {
    // keyring's messages never contain the secret itself.
    KeychainError::Unavailable(e.to_string())
}

impl SecretStore for OsKeychain {
    fn get(&self) -> Result<Option<String>, KeychainError> {
        match self.entry()?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(unavailable(e)),
        }
    }

    fn set(&self, secret: &str) -> Result<(), KeychainError> {
        self.entry()?.set_password(secret).map_err(unavailable)
    }

    fn delete(&self) -> Result<(), KeychainError> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(unavailable(e)),
        }
    }
}

/// A secret held in memory only. For tests and the screenshot tool.
#[derive(Default)]
pub struct MemoryStore {
    secret: Mutex<Option<String>>,
}

impl MemoryStore {
    #[must_use]
    pub fn with(secret: Option<&str>) -> Self {
        MemoryStore {
            secret: Mutex::new(secret.map(str::to_owned)),
        }
    }
}

impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print the secret.
        f.debug_struct("MemoryStore").finish_non_exhaustive()
    }
}

impl SecretStore for MemoryStore {
    fn get(&self) -> Result<Option<String>, KeychainError> {
        Ok(self.secret.lock().map(|s| s.clone()).unwrap_or_default())
    }

    fn set(&self, secret: &str) -> Result<(), KeychainError> {
        if let Ok(mut s) = self.secret.lock() {
            *s = Some(secret.to_owned());
        }
        Ok(())
    }

    fn delete(&self) -> Result<(), KeychainError> {
        if let Ok(mut s) = self.secret.lock() {
            *s = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trips_and_deletes() {
        let store = MemoryStore::default();
        assert_eq!(store.get().unwrap(), None);
        store.set("sk_one").unwrap();
        assert_eq!(store.get().unwrap().as_deref(), Some("sk_one"));
        store.set("sk_two").unwrap();
        assert_eq!(store.get().unwrap().as_deref(), Some("sk_two"));
        store.delete().unwrap();
        assert_eq!(store.get().unwrap(), None);
        // Deleting twice is fine.
        store.delete().unwrap();
    }

    #[test]
    fn debug_output_never_contains_the_secret() {
        let store = MemoryStore::with(Some("sk_secret"));
        assert!(!format!("{store:?}").contains("sk_secret"));
    }

    #[test]
    fn elevenlabs_entry_names() {
        assert_eq!(
            OsKeychain::elevenlabs_key(),
            OsKeychain::new("ClipForge", "elevenlabs-api-key")
        );
    }
}
