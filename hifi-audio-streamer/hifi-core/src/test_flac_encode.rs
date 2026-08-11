
use libflac_rs::*;

pub fn encode_chunk(pcm: &[i32]) -> Vec<u8> {
    let mut out = Vec::new();
    let config = libflac_rs::EncoderConfig::new(2, 16, 48000);
    // Let's see what Encoder::new expects
    let mut encoder = libflac_rs::Encoder::new(config).unwrap();
    // write to vec?
}

