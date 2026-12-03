use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use rand::RngCore;
use relay_core::{DeliveryPayload, StorageError};

pub const MASTER_KEY_REF: &str = "relay-outbox-master-key";

/// AEAD cipher encrypting DeliveryPayload rows with unique 96-bit nonces and delivery-scoped AAD.
#[derive(Clone)]
pub struct OutboxCipher {
    key_bytes: [u8; 32],
}

impl OutboxCipher {
    pub fn from_bytes(key_bytes: [u8; 32]) -> Self {
        Self { key_bytes }
    }

    pub fn generate_random() -> Self {
        let mut key_bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key_bytes);
        Self { key_bytes }
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.key_bytes
    }

    pub fn encrypt(
        &self,
        delivery_id: &str,
        payload: &DeliveryPayload,
    ) -> Result<(Vec<u8>, [u8; 12]), StorageError> {
        let plaintext = serde_json::to_vec(payload)
            .map_err(|e| StorageError::Crypto(format!("serialize payload failed: {e}")))?;
        let mut nonce_bytes = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce_bytes);

        let aad = build_aad(delivery_id, payload.schema_version);
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.key_bytes));
        let ciphertext = cipher
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &plaintext,
                    aad: &aad,
                },
            )
            .map_err(|_| StorageError::Crypto("AEAD encryption failed".to_string()))?;

        Ok((ciphertext, nonce_bytes))
    }

    pub fn decrypt(
        &self,
        delivery_id: &str,
        schema_version: u16,
        ciphertext: &[u8],
        nonce_bytes: &[u8],
    ) -> Result<DeliveryPayload, StorageError> {
        if nonce_bytes.len() != 12 {
            return Err(StorageError::Crypto("invalid AEAD nonce length".to_string()));
        }
        let aad = build_aad(delivery_id, schema_version);
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.key_bytes));
        let plaintext = cipher
            .decrypt(
                Nonce::from_slice(nonce_bytes),
                Payload {
                    msg: ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| StorageError::Crypto("AEAD decryption failed or tampered".to_string()))?;

        serde_json::from_slice(&plaintext)
            .map_err(|e| StorageError::Crypto(format!("deserialize payload failed: {e}")))
    }
}

fn build_aad(delivery_id: &str, schema_version: u16) -> Vec<u8> {
    format!("{delivery_id}|v{schema_version}").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use relay_core::Platform;

    #[test]
    fn encrypt_decrypt_roundtrip_and_aad_binding() {
        let cipher = OutboxCipher::generate_random();
        let payload = DeliveryPayload {
            schema_version: 1,
            event_id: "ev-1".to_string(),
            delivery_id: "del-1".to_string(),
            platform: Platform::Macos,
            device_label: "Mac".to_string(),
            app_id: "com.example.app".to_string(),
            app_name: "App".to_string(),
            title: "Secret title".to_string(),
            subtitle: None,
            body: Some("Secret body".to_string()),
            occurred_at: Utc::now(),
        };

        let (ct, nonce) = cipher.encrypt("del-1", &payload).unwrap();
        let decoded = cipher.decrypt("del-1", 1, &ct, &nonce).unwrap();
        assert_eq!(decoded, payload);

        // Wrong delivery_id AAD must fail
        assert!(cipher.decrypt("del-other", 1, &ct, &nonce).is_err());
    }
}
