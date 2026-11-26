//! Persistent API key store contract, in-memory test store, and key resolution (`onboard-plan` 3.2).

use std::sync::Mutex;

use rtt_core::{Config, KeyOrigin, Provider};

use crate::key::{ApiKey, KeySource};

/// Notice emitted when the stored credential's provider does not match `config.provider` (C-9).
pub const PROVIDER_MISMATCH_NOTICE: &str =
    "The saved key belongs to a different provider than the settings, so it is not used. Choose it again in the Settings tab.";

/// Persistent store for the user's own API key. Stores one key at a time.
pub trait KeyStore: Send + Sync {
    /// Loads the stored API key, or `Ok(None)` if no key is stored.
    fn load(&self) -> Result<Option<StoredKey>, KeyStoreError>;

    /// Saves or overwrites the stored API key.
    fn save(&self, key: &StoredKey) -> Result<(), KeyStoreError>;

    /// Deletes the stored API key. Returns `Ok(())` if no key was stored.
    fn delete(&self) -> Result<(), KeyStoreError>;
}

/// API key persisted alongside its associated [`Provider`].
///
/// [`ApiKey`]'s [`std::fmt::Debug`] always redacts the secret, so `StoredKey` never prints keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredKey {
    /// Provider this key belongs to.
    pub provider: Provider,
    /// Redacted API key wrapper.
    pub key: ApiKey,
}

/// User-facing error from [`KeyStore`] operations; never contains any API key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct KeyStoreError(pub String);

/// In-memory [`KeyStore`] implementation for deterministic unit and integration tests.
#[derive(Debug, Default)]
pub struct MemoryKeyStore {
    slot: Mutex<Option<StoredKey>>,
}

impl MemoryKeyStore {
    /// Creates an empty [`MemoryKeyStore`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a [`MemoryKeyStore`] pre-populated with `initial`.
    #[must_use]
    pub fn with_key(initial: StoredKey) -> Self {
        Self {
            slot: Mutex::new(Some(initial)),
        }
    }
}

impl KeyStore for MemoryKeyStore {
    fn load(&self) -> Result<Option<StoredKey>, KeyStoreError> {
        let guard = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(guard.clone())
    }

    fn save(&self, key: &StoredKey) -> Result<(), KeyStoreError> {
        let mut guard = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(key.clone());
        Ok(())
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        let mut guard = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = None;
        Ok(())
    }
}

/// Result of resolving the active API key according to C-9 priority order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedKey {
    /// Resolved API key, if available.
    pub key: Option<ApiKey>,
    /// Origin of `key`, or `None` when no key was resolved.
    pub origin: Option<KeyOrigin>,
    /// User-facing notices (for example, provider mismatch or key-store read failure).
    pub notices: Vec<String>,
}

/// Resolves the active API key in C-9 order:
/// 1. [`KeyStore::load`] when its provider matches `config.provider`.
/// 2. `env` (`OPENAI_API_KEY`) when `config.provider == Provider::OpenAi`.
/// 3. None.
#[must_use]
pub fn resolve_key(store: &dyn KeyStore, env: &KeySource, config: &Config) -> ResolvedKey {
    let mut notices = Vec::new();

    match store.load() {
        Ok(Some(stored)) if stored.provider == config.provider => {
            return ResolvedKey {
                key: Some(stored.key),
                origin: Some(KeyOrigin::Stored),
                notices,
            };
        }
        Ok(Some(_mismatch)) => {
            notices.push(PROVIDER_MISMATCH_NOTICE.to_string());
        }
        Ok(None) => {}
        Err(err) => {
            log::warn!("key store load failed: {err}");
            notices.push(format!("Could not read credential store: {err}"));
        }
    }

    if config.provider == Provider::OpenAi {
        if let Some(env_key) = env.resolve() {
            return ResolvedKey {
                key: Some(env_key),
                origin: Some(KeyOrigin::EnvVar),
                notices,
            };
        }
    }

    ResolvedKey {
        key: None,
        origin: None,
        notices,
    }
}

#[cfg(test)]
mod tests {
    use rtt_core::SecretText;

    use super::*;

    #[test]
    fn k2_stored_key_and_api_key_from_secret_never_expose_secret_in_debug() {
        let secret = SecretText::new("sk-proj-secret-value-a1b2").expect("secret");
        let api_key = ApiKey::from_secret(&secret);
        assert_eq!(api_key.last4(), "a1b2");

        let stored = StoredKey {
            provider: Provider::OpenAi,
            key: api_key,
        };
        let dbg = format!("{stored:?}");
        assert!(!dbg.contains("sk-proj-secret-value-a1b2"));
        assert!(!dbg.contains("a1b2"));
        assert!(dbg.contains("ApiKey([REDACTED])"));
    }

    #[test]
    fn memory_key_store_roundtrip_and_resolve_key_defaults_to_env_for_openai() {
        let store = MemoryKeyStore::new();
        assert_eq!(store.load().unwrap(), None);

        let key = ApiKey::new("sk-env-openai-9999").expect("key");
        let cfg = Config::default();
        let resolved = resolve_key(&store, &KeySource::Static(key.clone()), &cfg);
        assert_eq!(resolved.key, Some(key));
        assert_eq!(resolved.origin, Some(KeyOrigin::EnvVar));
        assert!(resolved.notices.is_empty());

        let stored_key = StoredKey {
            provider: Provider::OpenAi,
            key: ApiKey::new("sk-stored-openai-1234").expect("stored"),
        };
        store.save(&stored_key).unwrap();
        let resolved_stored = resolve_key(&store, &KeySource::Missing, &cfg);
        assert_eq!(resolved_stored.key, Some(stored_key.key));
        assert_eq!(resolved_stored.origin, Some(KeyOrigin::Stored));

        store.delete().unwrap();
        store.delete().unwrap(); // Deleting when empty is Ok.
        assert_eq!(store.load().unwrap(), None);
    }
}
