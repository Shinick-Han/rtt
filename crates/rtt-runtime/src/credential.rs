//! Windows Credential Manager key store (`onboard-plan` section 3.4, 4.5 I-1 & I-3).
//!
//! Persists the user's API key as a Windows generic credential (`CRED_TYPE_GENERIC`) under
//! target `"RTT/api-key"` with `UserName` = [`Provider::code`], `CredentialBlob` = UTF-8 key
//! bytes, and `Persist` = `CRED_PERSIST_LOCAL_MACHINE`.
//!
//! All `unsafe` Win32 FFI calls for credential storage are isolated to this module.

use std::ptr;

use rtt_core::Provider;
use rtt_llm::{ApiKey, KeyStore, KeyStoreError, StoredKey};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

/// Generic Windows Credential Manager target name for the active RTT API key (I-1).
pub const CREDENTIAL_TARGET: &str = "RTT/api-key";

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
        delete_target(CREDENTIAL_TARGET)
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

fn load_target(target: &str) -> Result<Option<StoredKey>, KeyStoreError> {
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
    let provider = Provider::from_code(&user_name).ok_or_else(|| {
        KeyStoreError("Saved credential has an invalid provider code.".to_string())
    })?;

    if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
        return Err(KeyStoreError("Saved credential is empty.".to_string()));
    }
    // SAFETY: `cred.CredentialBlob` is non-null and `cred.CredentialBlobSize` is the exact
    // byte length allocated by `CredReadW` inside the buffer managed by `guard`.
    let blob = unsafe {
        std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
    };
    let raw_key = std::str::from_utf8(blob)
        .map_err(|_| KeyStoreError("Saved credential has an invalid format.".to_string()))?;
    let key = ApiKey::new(raw_key)
        .ok_or_else(|| KeyStoreError("Saved credential is empty.".to_string()))?;

    Ok(Some(StoredKey { provider, key }))
}

fn save_target(target: &str, stored: &StoredKey) -> Result<(), KeyStoreError> {
    let mut target_w = encode_wide(target);
    let mut user_w = encode_wide(stored.provider.code());
    let mut blob = stored.key.expose().as_bytes().to_vec();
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

fn delete_target(target: &str) -> Result<(), KeyStoreError> {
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

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    struct DeleteOnDrop(String);

    impl Drop for DeleteOnDrop {
        fn drop(&mut self) {
            let _ = delete_target(&self.0);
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
        delete_target(&target).expect("delete absent");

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
        delete_target(&target).expect("delete credential");
        assert_eq!(load_target(&target).expect("load after delete"), None);
        delete_target(&target).expect("delete idempotent");
    }
}
