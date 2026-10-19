use sysinfo::System;

fn main() {
    let mut sys = System::new_all();
    sys.refresh_all();

    for (pid, process) in sys.processes() {
        if process.name().to_lowercase().contains("spotify") {
            println!(
                "Found Spotify! PID: {} Name: {}",
                pid.as_u32(),
                process.name()
            );
        }
    }
}
