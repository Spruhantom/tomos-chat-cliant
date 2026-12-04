//! AES-256-GCM message encryption for Pear replicated message records.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM},
    rand::{SecureRandom, SystemRandom},
};
use zeroize::Zeroize;

const AAD_PREFIX: &[u8] = b"tomchat/pear/message/v1";

fn associated_data(id: &str, sender_fingerprint: &str, created_at: u64) -> Vec<u8> {
    let mut aad = Vec::with_capacity(AAD_PREFIX.len() + id.len() + sender_fingerprint.len() + 24);
    aad.extend_from_slice(AAD_PREFIX);
    aad.push(0);
    aad.extend_from_slice(id.as_bytes());
    aad.push(0);
    aad.extend_from_slice(sender_fingerprint.as_bytes());
    aad.push(0);
    aad.extend_from_slice(created_at.to_string().as_bytes());
    aad
}

pub fn encrypt(
    key: &[u8; 32],
    plaintext: &str,
    id: &str,
    sender_fingerprint: &str,
    created_at: u64,
) -> Result<String, String> {
    if plaintext.is_empty() || plaintext.len() > 16 * 1024 {
        return Err("Message must contain between 1 byte and 16 KiB.".into());
    }
    let unbound = UnboundKey::new(&AES_256_GCM, key)
        .map_err(|_| "Could not initialise Pear message encryption.".to_string())?;
    let key = LessSafeKey::new(unbound);
    let mut nonce_bytes = [0u8; 12];
    SystemRandom::new()
        .fill(&mut nonce_bytes)
        .map_err(|_| "Could not generate a secure message nonce.".to_string())?;
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad = associated_data(id, sender_fingerprint, created_at);
    let mut ciphertext = plaintext.as_bytes().to_vec();
    if key
        .seal_in_place_append_tag(nonce, Aad::from(aad.as_slice()), &mut ciphertext)
        .is_err()
    {
        ciphertext.zeroize();
        return Err("Could not encrypt Pear message.".into());
    }
    let mut payload = Vec::with_capacity(12 + ciphertext.len());
    payload.extend_from_slice(&nonce_bytes);
    payload.extend_from_slice(&ciphertext);
    let encoded = STANDARD.encode(&payload);
    payload.zeroize();
    ciphertext.zeroize();
    Ok(encoded)
}

pub fn decrypt(
    key: &[u8; 32],
    encoded: &str,
    id: &str,
    sender_fingerprint: &str,
    created_at: u64,
) -> Result<String, String> {
    let mut payload = STANDARD
        .decode(encoded)
        .map_err(|_| "Stored Pear message is not valid base64.".to_string())?;
    if payload.len() < 12 + 16 || payload.len() > 24 * 1024 {
        payload.zeroize();
        return Err("Stored Pear message has an invalid ciphertext size.".into());
    }
    let mut nonce_bytes = [0u8; 12];
    nonce_bytes.copy_from_slice(&payload[..12]);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad = associated_data(id, sender_fingerprint, created_at);
    let unbound = UnboundKey::new(&AES_256_GCM, key)
        .map_err(|_| "Could not initialise Pear message decryption.".to_string())?;
    let key = LessSafeKey::new(unbound);
    let plaintext = key
        .open_in_place(nonce, Aad::from(aad.as_slice()), &mut payload[12..])
        .map_err(|_| "Pear message authentication failed.".to_string())?;
    let result = String::from_utf8(plaintext.to_vec())
        .map_err(|_| "Decrypted Pear message is not valid UTF-8.".to_string());
    payload.zeroize();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const FINGERPRINT: &str =
        "0123 4567 89AB CDEF 0123 4567 89AB CDEF 0123 4567 89AB CDEF 0123 4567 89AB CDEF";

    #[test]
    fn encrypts_and_decrypts_message_with_metadata_binding() {
        let key = [0x42; 32];
        let ciphertext = encrypt(&key, "hello Pear", "message-1", FINGERPRINT, 1234).unwrap();
        assert_eq!(
            decrypt(&key, &ciphertext, "message-1", FINGERPRINT, 1234).unwrap(),
            "hello Pear"
        );
        assert!(decrypt(&key, &ciphertext, "message-2", FINGERPRINT, 1234).is_err());
        assert!(decrypt(&key, &ciphertext, "message-1", FINGERPRINT, 1235).is_err());
    }

    #[test]
    fn rejects_tampered_ciphertext_and_oversized_messages() {
        let key = [0x24; 32];
        let ciphertext = encrypt(&key, "secret", "message-2", FINGERPRINT, 99).unwrap();
        let mut bytes = STANDARD.decode(ciphertext).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0x80;
        let tampered = STANDARD.encode(bytes);
        assert!(decrypt(&key, &tampered, "message-2", FINGERPRINT, 99).is_err());
        assert!(encrypt(&key, &"x".repeat(16 * 1024 + 1), "id", FINGERPRINT, 1).is_err());
    }
}
