fn main() {
    let config = libflac_rs::EncoderConfig::new(2, 16, 48000);
    let mut encoder = libflac_rs::Encoder::new(config);
    
    let pcm = vec![0i32; 4096 * 2];
    let res = encoder.encode(&pcm);
    
    println!("Encoded size: {}", res.len());
}
