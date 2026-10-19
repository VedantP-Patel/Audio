use alloc::vec::Vec;
use chacha20poly1305::{
    ChaCha20Poly1305, Key, Nonce,
    aead::{Aead, KeyInit},
};
use wasm_bindgen::prelude::*;
use x25519_dalek::{EphemeralSecret, PublicKey};

#[wasm_bindgen]
pub struct EcdhKeypair {
    secret: EphemeralSecret,
    public: PublicKey,
}

#[wasm_bindgen]
impl EcdhKeypair {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        let secret = EphemeralSecret::random();
        let public = PublicKey::from(&secret);
        Self { secret, public }
    }

    #[wasm_bindgen]
    pub fn get_public_key(&self) -> Vec<u8> {
        self.public.as_bytes().to_vec()
    }

    #[wasm_bindgen]
    pub fn derive_shared_secret(self, peer_pub_bytes: &[u8]) -> Result<Vec<u8>, JsValue> {
        if peer_pub_bytes.len() != 32 {
            return Err(JsValue::from_str("Invalid public key length"));
        }
        let mut bytes = [0u8; 32];
        bytes.copy_from_slice(peer_pub_bytes);
        let peer_pub = PublicKey::from(bytes);
        let shared_secret = self.secret.diffie_hellman(&peer_pub);
        Ok(shared_secret.as_bytes().to_vec())
    }
}

#[wasm_bindgen]
#[allow(deprecated)]
pub fn encrypt_master_key(shared_secret: &[u8], master_key: &[u8]) -> Result<Vec<u8>, JsValue> {
    if shared_secret.len() != 32 {
        return Err(JsValue::from_str("Invalid shared secret length"));
    }
    let key = Key::from_slice(shared_secret);
    let cipher = ChaCha20Poly1305::new(key);

    let mut nonce_bytes = [0u8; 12];
    getrandom::getrandom(&mut nonce_bytes).map_err(|_| JsValue::from_str("RNG failed"))?;
    let nonce = Nonce::from_slice(&nonce_bytes);

    let ciphertext = cipher
        .encrypt(nonce, master_key)
        .map_err(|_| JsValue::from_str("Encryption failed"))?;

    let mut result = Vec::with_capacity(12 + ciphertext.len());
    result.extend_from_slice(&nonce_bytes);
    result.extend_from_slice(&ciphertext);
    Ok(result)
}

#[wasm_bindgen]
#[allow(deprecated)]
pub fn decrypt_master_key(shared_secret: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, JsValue> {
    if shared_secret.len() != 32 {
        return Err(JsValue::from_str("Invalid shared secret length"));
    }
    if ciphertext.len() < 12 {
        return Err(JsValue::from_str("Ciphertext too short"));
    }

    let key = Key::from_slice(shared_secret);
    let cipher = ChaCha20Poly1305::new(key);

    let nonce = Nonce::from_slice(&ciphertext[0..12]);
    let actual_ciphertext = &ciphertext[12..];

    let plaintext = cipher
        .decrypt(nonce, actual_ciphertext)
        .map_err(|_| JsValue::from_str("Decryption failed"))?;
    Ok(plaintext)
}
