use hifi_core::asrc::AsrcPllEngine;
use hifi_core::codec::{OpusEncoderWrapper, OpusDecoderWrapper};
use hound::{WavWriter, WavSpec, SampleFormat};

fn main() {
    let sample_rate_in = 44100;
    let sample_rate_opus = 48000;
    let duration_secs = 5.0;
    let num_samples = (sample_rate_in as f32 * duration_secs) as usize;

    println!("Generating original test signal (1kHz + 5kHz + 10kHz + 15kHz sines) at {}Hz...", sample_rate_in);
    
    let mut original_pcm = Vec::with_capacity(num_samples);
    for i in 0..num_samples {
        let t = i as f32 / sample_rate_in as f32;
        let tone_1k = (t * 1000.0 * 2.0 * std::f32::consts::PI).sin();
        let tone_5k = (t * 5000.0 * 2.0 * std::f32::consts::PI).sin();
        let tone_10k = (t * 10000.0 * 2.0 * std::f32::consts::PI).sin();
        let tone_15k = (t * 15000.0 * 2.0 * std::f32::consts::PI).sin();
        let val = (tone_1k * 0.25) + (tone_5k * 0.25) + (tone_10k * 0.25) + (tone_15k * 0.25);
        original_pcm.push((val, val));
    }

    dump_wav("1_original_source.wav", sample_rate_in, &original_pcm);

    println!("Running ASRC ({}Hz -> {}Hz)...", sample_rate_in, sample_rate_opus);
    let mut asrc = AsrcPllEngine::new(sample_rate_opus as f32);
    asrc.set_ratio(sample_rate_in as f32, sample_rate_opus as f32);
    
    let mut post_asrc = Vec::new();
    for chunk in original_pcm.chunks(512) {
        post_asrc.extend(asrc.process_chunk(chunk));
    }
    dump_wav("2_post_asrc.wav", sample_rate_opus, &post_asrc);

    println!("Running Opus Encode & Decode at {}Hz...", sample_rate_opus);
    let encoder = OpusEncoderWrapper::new(sample_rate_opus, 192000).unwrap();
    let mut decoder = OpusDecoderWrapper::new(sample_rate_opus).unwrap();

    let mut post_opus = Vec::new();
    let mut flat_pcm = Vec::new();
    for &(l, r) in &post_asrc {
        flat_pcm.push(l as f32);
        flat_pcm.push(r as f32);
    }

    // Process in 480 frames (10ms) chunks
    for chunk in flat_pcm.chunks(960) {
        if chunk.len() < 960 { break; } // Discard partial frame

        let packet = encoder.encode_vec_float(chunk, 1500).unwrap();
        
        let mut decoded = vec![0.0f32; 960];
        let frames = decoder.decode_float(&packet, &mut decoded, false).unwrap();
        
        for i in 0..frames {
            post_opus.push((decoded[i*2], decoded[i*2+1]));
        }
    }
    
    dump_wav("3_post_opus_decode.wav", sample_rate_opus, &post_opus);
    
    println!("Dumping complete! Please analyze the WAV files.");
}

fn dump_wav(filename: &str, sample_rate: u32, data: &[(f32, f32)]) {
    let spec = WavSpec {
        channels: 2,
        sample_rate,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };
    let mut writer = WavWriter::create(filename, spec).unwrap();
    for &(l, r) in data {
        writer.write_sample(l).unwrap();
        writer.write_sample(r).unwrap();
    }
    writer.finalize().unwrap();
}
