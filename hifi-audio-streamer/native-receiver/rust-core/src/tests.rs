use super::*;
use proptest::prelude::*;
use chacha20poly1305::{XChaCha20Poly1305, KeyInit, AeadInPlace, XNonce, Key};
use std::sync::Arc;

#[test]
fn test_decrypt_packet_if_needed_success() {
    let key_bytes = [1u8; 32];
    let key_prefix = [2u8; 16];
    let cipher = XChaCha20Poly1305::new(Key::from_slice(&key_bytes));
    
    // Create plaintext packet
    let mut packet = vec![0u8; 100];
    for i in 0..100 { packet[i] = i as u8; }
    
    // Encrypt it like the broadcaster does
    let seq = 42u32;
    let mut nbuf = [0u8; 24];
    nbuf[0..8].copy_from_slice(&(seq as u64).to_le_bytes());
    nbuf[8..24].copy_from_slice(&key_prefix);
    let nonce = XNonce::from(nbuf);
    
    let tag = cipher.encrypt_in_place_detached(&nonce, b"", &mut packet).unwrap();
    packet.extend_from_slice(&tag); // Add 16 byte tag
    
    // Setup receiver state
    let e2ee_cipher = RwLock::new(Some((XChaCha20Poly1305::new(Key::from_slice(&key_bytes)), key_prefix)));
    
    // Decrypt
    let size = decrypt_packet_if_needed(&mut packet, &e2ee_cipher, seq);
    assert_eq!(size, Some(100));
    
    // Verify plaintext recovered
    for i in 0..100 {
        assert_eq!(packet[i], i as u8);
    }
}

#[test]
fn test_decrypt_packet_if_needed_wrong_key() {
    let key_bytes = [1u8; 32];
    let key_prefix = [2u8; 16];
    let cipher = XChaCha20Poly1305::new(Key::from_slice(&key_bytes));
    
    let mut packet = vec![0u8; 100];
    let seq = 42u32;
    let mut nbuf = [0u8; 24];
    nbuf[0..8].copy_from_slice(&(seq as u64).to_le_bytes());
    nbuf[8..24].copy_from_slice(&key_prefix);
    let nonce = XNonce::from(nbuf);
    let tag = cipher.encrypt_in_place_detached(&nonce, b"", &mut packet).unwrap();
    packet.extend_from_slice(&tag);
    
    // Setup receiver with wrong key
    let wrong_key = [9u8; 32];
    let e2ee_cipher = RwLock::new(Some((XChaCha20Poly1305::new(Key::from_slice(&wrong_key)), key_prefix)));
    
    // Decrypt should fail
    let size = decrypt_packet_if_needed(&mut packet, &e2ee_cipher, seq);
    assert_eq!(size, None);
}

#[test]
fn test_decrypt_packet_if_needed_corrupt_data() {
    let key_bytes = [1u8; 32];
    let key_prefix = [2u8; 16];
    let cipher = XChaCha20Poly1305::new(Key::from_slice(&key_bytes));
    
    let mut packet = vec![0u8; 100];
    let seq = 42u32;
    let mut nbuf = [0u8; 24];
    nbuf[0..8].copy_from_slice(&(seq as u64).to_le_bytes());
    nbuf[8..24].copy_from_slice(&key_prefix);
    let nonce = XNonce::from(nbuf);
    let tag = cipher.encrypt_in_place_detached(&nonce, b"", &mut packet).unwrap();
    packet.extend_from_slice(&tag);
    
    // Corrupt the packet!
    packet[50] ^= 0xFF;
    
    let e2ee_cipher = RwLock::new(Some((XChaCha20Poly1305::new(Key::from_slice(&key_bytes)), key_prefix)));
    let size = decrypt_packet_if_needed(&mut packet, &e2ee_cipher, seq);
    assert_eq!(size, None);
}

// Fuzz test the parse_audio_packet function to ensure it doesn't panic on malformed bytes
proptest! {
    #[test]
    fn fuzz_parse_audio_packet(data in prop::collection::vec(any::<u8>(), 0..2000)) {
        let ring = crossbeam_queue::ArrayQueue::new(10);
        let mut opus_decoder = hifi_core::codec::OpusDecoderWrapper::new(48000, 2);
        let mut flac_decoder = hifi_core::codec::FlacDecoderWrapper::new();
        let mut dedup = hifi_core::dsp::DuplicateFilter::new();
        let mut last_seq = 0u32;
        
        // This should not panic
        parse_audio_packet(
            &data,
            &ring,
            Some(&mut opus_decoder),
            Some(&mut flac_decoder),
            &mut dedup,
            &mut last_seq
        );
    }
}
