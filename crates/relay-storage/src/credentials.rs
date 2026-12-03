use base64::Engine as _;
use relay_core::{Credential, StorageError};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::RwLock;

use crate::crypto::{OutboxCipher, MASTER_KEY_REF};

const SERVICE_NAME: &str = "dev.relay.desktop";

#[derive(Serialize, Deserialize)]
struct StoredCredentialJson {
    webhook_url: String,
    signing_secret: Option<String>,
    auth_header_name: Option<String>,
    auth_header_value: Option<String>,
}

/// Abstract secret storage backed by OS credential manager (or explicit session-only memory).
/// Never silently degrades to plaintext disk files.
pub trait CredentialStore: Send + Sync {
    fn is_persistent(&self) -> bool;
    fn is_available(&self) -> bool;
    fn get_credential(&self, credential_ref: &str) -> Result<Credential, StorageError>;
    fn set_credential(&self, credential_ref: &str, cred: &Credential) -> Result<(), StorageError>;
    fn delete_credential(&self, credential_ref: &str) -> Result<(), StorageError>;
    fn get_or_create_master_key(&self) -> Result<[u8; 32], StorageError>;
}

/// OS native keyring store (macOS Keychain / Windows Credential Manager / Linux Secret Service).
pub struct OsKeyringStore;

impl OsKeyringStore {
    fn has_persistent_backend() -> bool {
        matches!(
            keyring::default::default_credential_builder().persistence(),
            keyring::credential::CredentialPersistence::UntilDelete
        )
    }

    fn entry(key: &str) -> Result<keyring::Entry, StorageError> {
        // Guard against keyring falling back to its non-persistent mock store.
        if !Self::has_persistent_backend() {
            return Err(StorageError::CredentialStoreUnavailable(
                "OS keyring backend is not persistent".to_string(),
            ));
        }
        keyring::Entry::new(SERVICE_NAME, key)
            .map_err(|e| StorageError::CredentialStoreUnavailable(e.to_string()))
    }
}

impl CredentialStore for OsKeyringStore {
    fn is_persistent(&self) -> bool {
        Self::has_persistent_backend()
    }

    fn is_available(&self) -> bool {
        Self::has_persistent_backend() && Self::entry("relay-probe").is_ok()
    }

    fn get_credential(&self, credential_ref: &str) -> Result<Credential, StorageError> {
        let entry = Self::entry(credential_ref)?;
        let raw = entry.get_password().map_err(|e| match e {
            keyring::Error::NoEntry => StorageError::NotFound(credential_ref.to_string()),
            other => StorageError::CredentialStoreUnavailable(other.to_string()),
        })?;
        let parsed: StoredCredentialJson = serde_json::from_str(&raw)
            .map_err(|e| StorageError::Crypto(format!("corrupt credential entry: {e}")))?;
        Ok(Credential {
            webhook_url: parsed.webhook_url,
            signing_secret: parsed.signing_secret,
            auth_header_name: parsed.auth_header_name,
            auth_header_value: parsed.auth_header_value,
        })
    }

    fn set_credential(&self, credential_ref: &str, cred: &Credential) -> Result<(), StorageError> {
        let entry = Self::entry(credential_ref)?;
        let payload = StoredCredentialJson {
            webhook_url: cred.webhook_url.clone(),
            signing_secret: cred.signing_secret.clone(),
            auth_header_name: cred.auth_header_name.clone(),
            auth_header_value: cred.auth_header_value.clone(),
        };
        let serialized = serde_json::to_string(&payload)
            .map_err(|e| StorageError::Crypto(format!("serialize credential failed: {e}")))?;
        entry
            .set_password(&serialized)
            .map_err(|e| StorageError::CredentialStoreUnavailable(e.to_string()))
    }

    fn delete_credential(&self, credential_ref: &str) -> Result<(), StorageError> {
        let entry = Self::entry(credential_ref)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(StorageError::CredentialStoreUnavailable(e.to_string())),
        }
    }

    fn get_or_create_master_key(&self) -> Result<[u8; 32], StorageError> {
        let entry = Self::entry(MASTER_KEY_REF)?;
        match entry.get_password() {
            Ok(encoded) => decode_key_b64(&encoded),
            Err(keyring::Error::NoEntry) => {
                let cipher = OutboxCipher::generate_random();
                let encoded = base64::engine::general_purpose::STANDARD.encode(cipher.as_bytes());
                entry
                    .set_password(&encoded)
                    .map_err(|e| StorageError::CredentialStoreUnavailable(e.to_string()))?;
                Ok(*cipher.as_bytes())
            }
            Err(e) => Err(StorageError::CredentialStoreUnavailable(e.to_string())),
        }
    }
}

/// Explicit session-only in-memory credential store (for unit tests or explicit session-only mode).
pub struct SessionMemoryCredentialStore {
    secrets: RwLock<HashMap<String, Credential>>,
    master_key: [u8; 32],
}

impl SessionMemoryCredentialStore {
    pub fn new() -> Self {
        Self {
            secrets: RwLock::new(HashMap::new()),
            master_key: *OutboxCipher::generate_random().as_bytes(),
        }
    }
}

impl Default for SessionMemoryCredentialStore {
    fn default() -> Self {
        Self::new()
    }
}

impl CredentialStore for SessionMemoryCredentialStore {
    fn is_persistent(&self) -> bool {
        false
    }

    fn is_available(&self) -> bool {
        true
    }

    fn get_credential(&self, credential_ref: &str) -> Result<Credential, StorageError> {
        self.secrets
            .read()
            .unwrap()
            .get(credential_ref)
            .cloned()
            .ok_or_else(|| StorageError::NotFound(credential_ref.to_string()))
    }

    fn set_credential(&self, credential_ref: &str, cred: &Credential) -> Result<(), StorageError> {
        self.secrets
            .write()
            .unwrap()
            .insert(credential_ref.to_string(), cred.clone());
        Ok(())
    }

    fn delete_credential(&self, credential_ref: &str) -> Result<(), StorageError> {
        self.secrets.write().unwrap().remove(credential_ref);
        Ok(())
    }

    fn get_or_create_master_key(&self) -> Result<[u8; 32], StorageError> {
        Ok(self.master_key)
    }
}

fn decode_key_b64(encoded: &str) -> Result<[u8; 32], StorageError> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|e| StorageError::Crypto(format!("invalid master key base64: {e}")))?;
    if raw.len() != 32 {
        return Err(StorageError::Crypto("master key must be 32 bytes".to_string()));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&raw);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_keyring_uses_persistent_native_backend() {
        let store = OsKeyringStore;
        assert!(store.is_persistent());
        assert!(store.is_available());
    }
}
