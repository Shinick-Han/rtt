//! Windows Credential Manager key store (`onboard-plan` section 3.4).
//!
//! M0 provides the placeholder implementation; M1 (W9) implements generic credential
//! persistence under target `"RTT/api-key"` (section 4.5 I-1).

use rtt_llm::{KeyStore, KeyStoreError, StoredKey};

/// Windows Credential Manager store (generic credential `"RTT/api-key"`).
///
/// M0 placeholder: `load` returns `Ok(None)`, `save` and `delete` are no-ops returning `Ok(())`.
#[derive(Debug, Clone, Copy, Default)]
pub struct CredentialKeyStore;

impl KeyStore for CredentialKeyStore {
    fn load(&self) -> Result<Option<StoredKey>, KeyStoreError> {
        Ok(None)
    }

    fn save(&self, _key: &StoredKey) -> Result<(), KeyStoreError> {
        Ok(())
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        Ok(())
    }
}
