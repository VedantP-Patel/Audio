use mdns_sd::*; fn main() { let info = ServiceInfo::new("_hifi-streamer._udp.local.", "Receiver", "android.local.", "", 41234, None); }
