use std::sync::{Arc, Mutex};
use opus::{Encoder, Decoder, Channels, Application};

pub struct OpusEncoderWrapper {
    encoder: Arc<Mutex<Encoder>>,
}

impl OpusEncoderWrapper {
    pub fn new(sample_rate: u32) -> Result<Self, String> {
        // Use Application::Audio for full frequency response instead of LowDelay (which is for VoIP/Speech)
        let mut encoder = Encoder::new(sample_rate, Channels::Stereo, Application::Audio).map_err(|e| e.to_string())?;
        let _ = encoder.set_bitrate(opus::Bitrate::Bits(192000));
        let _ = encoder.set_bandwidth(opus::Bandwidth::Fullband); // Force 20kHz bandwidth
        let _ = encoder.set_inband_fec(true);
        let _ = encoder.set_packet_loss_perc(5);
        Ok(Self {
            encoder: Arc::new(Mutex::new(encoder)),
        })
    }

    pub fn encode_vec_float(&self, input: &[f32], max_size: usize) -> Result<Vec<u8>, String> {
        let mut encoder = self.encoder.lock().unwrap();
        encoder.encode_vec_float(input, max_size).map_err(|e| e.to_string())
    }
}

pub struct OpusDecoderWrapper {
    decoder: Decoder,
}

impl OpusDecoderWrapper {
    pub fn new(sample_rate: u32) -> Result<Self, String> {
        let decoder = Decoder::new(sample_rate, Channels::Stereo).map_err(|e| e.to_string())?;
        Ok(Self {
            decoder,
        })
    }

    pub fn decode_float(&mut self, input: &[u8], output: &mut [f32], fec: bool) -> Result<usize, String> {
        self.decoder.decode_float(input, output, fec).map_err(|e| e.to_string())
    }
}

pub struct FlacEncoderWrapper {
    sample_rate: u32,
}

impl FlacEncoderWrapper {
    pub fn new(sample_rate: u32) -> Result<Self, String> {
        Ok(Self { sample_rate })
    }

    pub fn encode_vec_float(&self, input: &[f32]) -> Result<Vec<u8>, String> {
        let config = libflac_rs::EncoderConfig::new(2, 16, self.sample_rate);
        let encoder = libflac_rs::Encoder::new(config);
        
        let mut pcm = Vec::with_capacity(input.len());
        for &v in input {
            let sample = (v * 32767.0).clamp(-32768.0, 32767.0) as i32;
            pcm.push(sample);
        }
        
        // encode() generates a complete valid FLAC file containing this chunk
        let res = encoder.encode(&pcm);
        Ok(res)
    }
}

pub struct FlacDecoderWrapper {
    // claxon decoder is not Send because it holds a cursor to the reader.
    // Instead we can just create a decoder on the fly for each packet!
}

impl FlacDecoderWrapper {
    pub fn new() -> Self {
        Self {}
    }

    pub fn decode_float(&self, input: &[u8], output: &mut [f32]) -> Result<usize, String> {
        let mut cursor = std::io::Cursor::new(input);
        let mut reader = claxon::FlacReader::new(&mut cursor).map_err(|e| e.to_string())?;
        let mut out_idx = 0;
        for sample in reader.samples() {
            if let Ok(s) = sample {
                if out_idx < output.len() {
                    output[out_idx] = s as f32 / 32768.0;
                    out_idx += 1;
                }
            }
        }
        Ok(out_idx / 2) // return number of frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_flac_encode() {
        let wrapper = FlacEncoderWrapper::new(48000).unwrap();
        let input = vec![0.0f32; 100];
        let encoded = wrapper.encode_vec_float(&input).unwrap();
        println!("Encoded size: {}", encoded.len());
        assert!(encoded.len() > 0, "Encoded size is 0!");
    }
}
