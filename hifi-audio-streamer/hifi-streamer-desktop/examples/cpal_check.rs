use cpal::traits::{DeviceTrait, HostTrait};

fn main() {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .expect("no output device available");
    let default_config = device
        .default_output_config()
        .expect("error while querying configs");
    println!(
        "Default Output Device: {}",
        device.name().unwrap_or_else(|_| "Unknown".to_string())
    );
    println!("Default Sample Rate: {}", default_config.sample_rate().0);
    println!("Channels: {}", default_config.channels());
}
