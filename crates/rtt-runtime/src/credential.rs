//! Windows Credential Manager key store (`onboard-plan` section 3.4, 4.5 I-1 & I-3).
//!
//! Persists the user's API key as a Windows generic credential (`CRED_TYPE_GENERIC`) under
//! target `"RTT/api-key"` with `UserName` = [`Provider::code`], `CredentialBlob` = UTF-8 key
//! bytes, and `Persist` = `CRED_PERSIST_LOCAL_MACHINE`.
//!
//! The Soniox key lives in its own credential, `"RTT/soniox-api-key"`, because it is not an LLM
//! [`Provider`] key.
//!
//! All `unsafe` Win32 FFI calls for credential storage are isolated to this module.

use std::ptr;

use rtt_core::{Provider, SecretText};
use rtt_llm::{ApiKey, KeyStore, KeyStoreError, StoredKey};
use rtt_session_core::{KeyOrigin, SonioxKeyStore};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

/// Generic Windows Credential Manager target name for the active RTT API key (I-1).
pub const CREDENTIAL_TARGET: &str = "RTT/api-key";

/// Generic Windows Credential Manager target name for the Soniox API key.
pub const SONIOX_CREDENTIAL_TARGET: &str = "RTT/soniox-api-key";

/// Windows Credential Manager store (generic credential `"RTT/api-key"`).
#[derive(Debug, Clone, Copy, Default)]
pub struct CredentialKeyStore;

impl KeyStore for CredentialKeyStore {
    fn load(&self) -> Result<Option<StoredKey>, KeyStoreError> {
        load_target(CREDENTIAL_TARGET)
    }

    fn save(&self, key: &StoredKey) -> Result<(), KeyStoreError> {
        save_target(CREDENTIAL_TARGET, key)
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        delete_generic_credential(CREDENTIAL_TARGET)
    }
}

/// Windows Credential Manager store for the Soniox key (generic credential `"RTT/soniox-api-key"`).
#[derive(Debug, Clone, Copy, Default)]
pub struct SonioxCredentialStore;

impl SonioxKeyStore for SonioxCredentialStore {
    fn load(&self) -> Result<Option<SecretText>, String> {
        load_soniox_target(SONIOX_CREDENTIAL_TARGET).map_err(|err| err.0)
    }

    fn save(&self, key: &SecretText) -> Result<(), String> {
        write_generic_credential(SONIOX_CREDENTIAL_TARGET, "soniox", key.expose().as_bytes())
            .map_err(|err| err.0)
    }

    fn delete(&self) -> Result<(), String> {
        delete_generic_credential(SONIOX_CREDENTIAL_TARGET).map_err(|err| err.0)
    }
}

struct CredGuard(*mut CREDENTIALW);

impl Drop for CredGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by a successful `CredReadW` call and is freed
            // exactly once via `CredFree`.
            unsafe {
                CredFree(self.0.cast());
            }
            self.0 = ptr::null_mut();
        }
    }
}

fn encode_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Reads a generic credential as `(user name, blob)`, or `None` when `target` does not exist.
fn read_generic_credential(target: &str) -> Result<Option<(String, Vec<u8>)>, KeyStoreError> {
    let target_w = encode_wide(target);
    let mut cred_ptr: *mut CREDENTIALW = ptr::null_mut();

    // SAFETY: `target_w` is null-terminated UTF-16 and `cred_ptr` is a valid out pointer.
    let read_res = unsafe {
        CredReadW(
            PCWSTR(target_w.as_ptr()),
            CRED_TYPE_GENERIC,
            None,
            &mut cred_ptr,
        )
    };
    if let Err(err) = read_res {
        if err.code() == ERROR_NOT_FOUND.to_hresult() {
            return Ok(None);
        }
        return Err(KeyStoreError(format!(
            "Could not read Windows credential ({})",
            err.code()
        )));
    }

    let guard = CredGuard(cred_ptr);
    if guard.0.is_null() {
        return Ok(None);
    }

    // SAFETY: `CredReadW` succeeded and returned a non-null `CREDENTIALW` owned by `guard`
    // for the duration of this function.
    let cred = unsafe { &*guard.0 };

    if cred.UserName.is_null() {
        return Err(KeyStoreError(
            "Saved credential is missing provider information.".to_string(),
        ));
    }
    // SAFETY: `cred.UserName` is a non-null, null-terminated UTF-16 string owned by the
    // `CREDENTIALW` buffer managed by `guard`.
    let user_name = unsafe { cred.UserName.to_string() }.map_err(|_| {
        KeyStoreError("Could not read provider information from saved credential.".to_string())
    })?;

    if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
        return Err(KeyStoreError("Saved credential is empty.".to_string()));
    }
    // SAFETY: `cred.CredentialBlob` is non-null and `cred.CredentialBlobSize` is the exact
    // byte length allocated by `CredReadW` inside the buffer managed by `guard`.
    let blob = unsafe {
        std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
    };
    Ok(Some((user_name, blob.to_vec())))
}

fn write_generic_credential(
    target: &str,
    user_name: &str,
    raw_bytes: &[u8],
) -> Result<(), KeyStoreError> {
    let mut target_w = encode_wide(target);
    let mut user_w = encode_wide(user_name);
    let mut blob = raw_bytes.to_vec();
    let blob_len =
        u32::try_from(blob.len()).map_err(|_| KeyStoreError("API key is too long.".to_string()))?;

    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target_w.as_mut_ptr()),
        CredentialBlobSize: blob_len,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(user_w.as_mut_ptr()),
        ..Default::default()
    };

    // SAFETY: `cred` points to live null-terminated UTF-16 buffers (`target_w`, `user_w`) and
    // a live byte buffer (`blob`) of length `blob_len` for the entire duration of `CredWriteW`.
    let write_res = unsafe { CredWriteW(&cred, 0) };
    blob.fill(0);

    write_res.map_err(|err| {
        KeyStoreError(format!(
            "Could not save Windows credential ({})",
            err.code()
        ))
    })
}

fn delete_generic_credential(target: &str) -> Result<(), KeyStoreError> {
    let target_w = encode_wide(target);

    // SAFETY: `target_w` is a valid null-terminated UTF-16 string.
    let del_res = unsafe { CredDeleteW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, None) };
    match del_res {
        Ok(()) => Ok(()),
        Err(err) if err.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
        Err(err) => Err(KeyStoreError(format!(
            "Could not delete Windows credential ({})",
            err.code()
        ))),
    }
}

fn key_text(blob: &[u8]) -> Result<&str, KeyStoreError> {
    std::str::from_utf8(blob)
        .map_err(|_| KeyStoreError("Saved credential has an invalid format.".to_string()))
}

fn empty_key() -> KeyStoreError {
    KeyStoreError("Saved credential is empty.".to_string())
}

fn load_target(target: &str) -> Result<Option<StoredKey>, KeyStoreError> {
    let Some((user_name, blob)) = read_generic_credential(target)? else {
        return Ok(None);
    };
    let provider = Provider::from_code(&user_name).ok_or_else(|| {
        KeyStoreError("Saved credential has an invalid provider code.".to_string())
    })?;
    let key = ApiKey::new(key_text(&blob)?).ok_or_else(empty_key)?;
    Ok(Some(StoredKey { provider, key }))
}

fn save_target(target: &str, stored: &StoredKey) -> Result<(), KeyStoreError> {
    write_generic_credential(
        target,
        stored.provider.code(),
        stored.key.expose().as_bytes(),
    )
}

fn load_soniox_target(target: &str) -> Result<Option<SecretText>, KeyStoreError> {
    let Some((_, blob)) = read_generic_credential(target)? else {
        return Ok(None);
    };
    SecretText::new(key_text(&blob)?)
        .ok_or_else(empty_key)
        .map(Some)
}

/// Resolves the Soniox API key: the stored credential first, then `SONIOX_API_KEY`.
#[must_use]
pub fn resolve_soniox_key(store: &dyn SonioxKeyStore) -> (Option<SecretText>, Option<KeyOrigin>) {
    let env_key = std::env::var("SONIOX_API_KEY")
        .ok()
        .and_then(SecretText::new);
    resolve_soniox_key_from(store, env_key)
}

fn resolve_soniox_key_from(
    store: &dyn SonioxKeyStore,
    env_key: Option<SecretText>,
) -> (Option<SecretText>, Option<KeyOrigin>) {
    let stored = store.load().unwrap_or_else(|reason| {
        log::warn!("could not load the saved Soniox key: {reason}");
        None
    });
    let origin = if stored.is_some() {
        Some(KeyOrigin::Stored)
    } else {
        env_key.as_ref().map(|_| KeyOrigin::EnvVar)
    };
    (stored.or(env_key), origin)
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    struct DeleteOnDrop(String);

    impl Drop for DeleteOnDrop {
        fn drop(&mut self) {
            let _ = delete_generic_credential(&self.0);
        }
    }

    #[test]
    #[ignore = "I-3: writes and deletes a real Windows Credential Manager test entry under RTT/test-<nonce>"]
    fn i_t1_credential_roundtrip_save_load_delete() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let target = format!("RTT/test-{}-{nanos}", std::process::id());
        let _cleanup = DeleteOnDrop(target.clone());

        // Initially absent; deleting absent target is Ok.
        assert_eq!(load_target(&target).expect("load absent"), None);
        delete_generic_credential(&target).expect("delete absent");

        // Save OpenRouter key and read it back, verifying provider code and key roundtrip.
        let first = StoredKey {
            provider: Provider::OpenRouter,
            key: ApiKey::new("sk-or-v1-synthetic-roundtrip-1111").expect("valid test key"),
        };
        save_target(&target, &first).expect("save first credential");
        let loaded_first = load_target(&target).expect("load first credential");
        assert_eq!(loaded_first, Some(first));

        // Overwrite with another provider and verify replacement.
        let second = StoredKey {
            provider: Provider::Anthropic,
            key: ApiKey::new("sk-ant-api03-synthetic-roundtrip-2222").expect("valid test key"),
        };
        save_target(&target, &second).expect("overwrite credential");
        let loaded_second = load_target(&target).expect("load overwritten credential");
        assert_eq!(loaded_second, Some(second));

        // Delete and confirm absence (and idempotent second delete).
        delete_generic_credential(&target).expect("delete credential");
        assert_eq!(load_target(&target).expect("load after delete"), None);
        delete_generic_credential(&target).expect("delete idempotent");

        // The Soniox credential is not tied to an LLM provider code.
        let soniox = SecretText::new("soniox-synthetic-roundtrip-3333");
        write_generic_credential(
            &target,
            "soniox",
            soniox.as_ref().unwrap().expose().as_bytes(),
        )
        .expect("save soniox credential");
        assert_eq!(load_soniox_target(&target).expect("load soniox"), soniox);
        assert!(load_target(&target).is_err());
        delete_generic_credential(&target).expect("delete soniox credential");
        assert_eq!(load_soniox_target(&target).expect("after delete"), None);
    }

    struct MemorySonioxStore(std::sync::Mutex<Option<SecretText>>);

    impl SonioxKeyStore for MemorySonioxStore {
        fn load(&self) -> Result<Option<SecretText>, String> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn save(&self, key: &SecretText) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(key.clone());
            Ok(())
        }
        fn delete(&self) -> Result<(), String> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }

    #[test]
    fn soniox_key_prefers_the_stored_one_and_falls_back_to_the_environment() {
        let store = MemorySonioxStore(std::sync::Mutex::new(None));
        let stored = SecretText::new("soniox-stored-1111").unwrap();
        let env = SecretText::new("soniox-env-2222");
        assert_eq!(resolve_soniox_key_from(&store, None), (None, None));

        store.save(&stored).unwrap();
        assert_eq!(
            resolve_soniox_key_from(&store, env.clone()),
            (Some(stored), Some(KeyOrigin::Stored))
        );
        store.delete().unwrap();
        assert_eq!(
            resolve_soniox_key_from(&store, env.clone()),
            (env, Some(KeyOrigin::EnvVar))
        );
    }
}
