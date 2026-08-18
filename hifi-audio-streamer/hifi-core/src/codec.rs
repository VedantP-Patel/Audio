use std::sync::{Arc, Mutex};
use opus::{Encoder, Decoder, Channels, Application};

pub struct OpusEncoderWrapper {
    encoder: Arc<Mutex<Encoder>>,
}

impl OpusEncoderWrapper {
    pub fn new(sample_rate: u32, bitrate: u32) -> Result<Self, String> {
        // Use Application::Audio for full frequency response instead of LowDelay (which is for VoIP/Speech)
        let mut encoder = Encoder::new(sample_rate, Channels::Stereo, Application::Audio).map_err(|e| e.to_string())?;
        let _ = encoder.set_bitrate(opus::Bitrate::Bits(bitrate as i32));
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
    bits_per_sample: u32,
}

impl FlacEncoderWrapper {
    pub fn new(sample_rate: u32, bits_per_sample: u32) -> Result<Self, String> {
        Ok(Self { sample_rate, bits_per_sample })
    }

    pub fn encode_vec_float(&self, input: &[f32]) -> Result<Vec<u8>, String> {
        let config = libflac_rs::EncoderConfig::new(2, self.bits_per_sample, self.sample_rate);
        let encoder = libflac_rs::Encoder::new(config);
        
        let mut pcm = Vec::with_capacity(input.len());
        let multiplier = if self.bits_per_sample == 24 { 8388607.0 } else { 32767.0 };
        let min_val = if self.bits_per_sample == 24 { -8388608.0 } else { -32768.0 };
        for &v in input {
            let sample = (v * multiplier).clamp(min_val, multiplier) as i32;
            pcm.push(sample);
        }
        
        // encode() generates a complete valid FLAC file containing this chunk
        let res = encoder.encode(&pcm);
        Ok(res)
    }
}

use symphonia::core::io::{MediaSourceStream, ReadOnlySource};
use symphonia::core::probe::Hint;
use symphonia::core::formats::FormatOptions;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::audio::SampleBuffer;

pub struct FlacDecoderWrapper {
}

impl FlacDecoderWrapper {
    pub fn new() -> Self {
        Self {}
    }

    pub fn decode_float(&self, input: &[u8], output: &mut [f32]) -> Result<usize, String> {
        let src = std::io::Cursor::new(input.to_vec());
        let mss = MediaSourceStream::new(Box::new(ReadOnlySource::new(src)), Default::default());
        
        let mut hint = Hint::new();
        hint.with_extension("flac");
        
        let format_opts = FormatOptions {
            enable_gapless: false,
            ..Default::default()
        };
        let metadata_opts = MetadataOptions::default();
        
        let mut probed = symphonia::default::get_probe()
            .format(&hint, mss, &format_opts, &metadata_opts)
            .map_err(|e| e.to_string())?;
            
        let track = probed.format.default_track().ok_or("No track found")?;
        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| e.to_string())?;
            
        let packet = probed.format.next_packet().map_err(|e| e.to_string())?;
        let decoded = decoder.decode(&packet).map_err(|e| e.to_string())?;
        
        let mut sample_buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, *decoded.spec());
        sample_buf.copy_interleaved_ref(decoded);
        
        let samples = sample_buf.samples();
        let len = std::cmp::min(samples.len(), output.len());
        output[..len].copy_from_slice(&samples[..len]);
        
        Ok(len / 2) // return number of frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_flac_encode() {
        let wrapper = FlacEncoderWrapper::new(48000, 16).unwrap();
        let input = vec![0.0f32; 100];
        let encoded = wrapper.encode_vec_float(&input).unwrap();
        println!("Encoded size: {}", encoded.len());
        assert!(encoded.len() > 0, "Encoded size is 0!");
    }
}
