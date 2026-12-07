use hifi_core::dsp;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::WebviewUrl;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::WebviewWindowBuilder;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::{Emitter, Manager};

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[derive(Clone, serde::Serialize)]
struct HotkeyPayload {
    action: String,
}

#[tauri::command]
// The body is desktop-only; on mobile both parameters are genuinely unused, and
// `tauri::Window` has to be taken by value because that is how Tauri's command
// extractor supplies it — a reference is not a valid command signature.
#[cfg_attr(any(target_os = "android", target_os = "ios"), allow(unused_variables))]
#[allow(clippy::needless_pass_by_value)]
fn toggle_hud_mode(window: tauri::Window, enable: bool) {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if enable {
            let _ = window.set_decorations(false);
            let _ = window.set_always_on_top(true);
            let _ = window.set_size(tauri::Size::Physical(tauri::PhysicalSize {
                width: 800,
                height: 320,
            }));
        } else {
            let _ = window.set_decorations(true);
            let _ = window.set_always_on_top(false);
            let _ = window.set_size(tauri::Size::Physical(tauri::PhysicalSize {
                width: 1400,
                height: 900,
            }));
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::sync::Arc;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::sync::atomic::{AtomicBool, Ordering};

mod e2e_test;

/// Where the desktop sender's diagnostic log lives, resolved once per process.
///
/// Nine call sites used to name `C:\Users\Vedan\tauri_debug.log` as a literal.
/// That is one developer's home directory, and every one of those calls discarded
/// its error with `let _ =`, so on any other machine the entire diagnostic channel
/// was silently dead — which is exactly the channel someone reaches for when the
/// sender will not connect on *their* machine. Two smaller bugs travelled with it:
/// the appends used `OpenOptions::append()` without `create(true)`, so they wrote
/// nothing until some earlier call had made the file, and the first write used
/// `fs::write`, which truncates.
///
/// Resolution order is the platform's own convention, falling back to the temp
/// directory, which is writable everywhere. `%LOCALAPPDATA%` is checked before
/// `HOME` because MSYS and Git Bash set `HOME` on Windows too.
fn debug_log_path() -> &'static std::path::Path {
    static PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                if cfg!(target_os = "macos") {
                    std::env::var_os("HOME")
                        .map(|h| std::path::PathBuf::from(h).join("Library/Logs"))
                } else {
                    None
                }
            })
            .or_else(|| std::env::var_os("XDG_STATE_HOME").map(std::path::PathBuf::from))
            .or_else(|| {
                std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/state"))
            })
            .unwrap_or_else(std::env::temp_dir)
            .join("hifi-audio-streamer");

        // A directory that cannot be created leaves the log somewhere rather than
        // nowhere: the whole point of this function is that the write succeeds.
        if std::fs::create_dir_all(&base).is_err() {
            return std::env::temp_dir().join("hifi-streamer-desktop.log");
        }
        base.join("desktop-sender.log")
    })
}

/// Append one line to the diagnostic log.
///
/// The first call in the process truncates, so a log is one run of the sender
/// rather than an unbounded accumulation of every run since install — the
/// behaviour the original truncating `fs::write` was reaching for, without it
/// erasing the earlier lines of the *same* run.
fn debug_log(line: &str) {
    use std::io::Write;
    static FRESH: std::sync::Once = std::sync::Once::new();
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true);
    let mut truncating = false;
    FRESH.call_once(|| truncating = true);
    if truncating {
        opts.write(true).truncate(true);
    } else {
        opts.append(true);
    }
    if let Ok(mut f) = opts.open(debug_log_path()) {
        let _ = writeln!(f, "{line}");
    }
}

fn build_receiver_tcp_candidates(target_ip: &str, preferred_port: u16) -> Vec<String> {
    let trimmed = target_ip.trim();
    let (host, base_port) = if let Ok(addr) = trimmed.parse::<std::net::SocketAddr>() {
        (addr.ip().to_string(), addr.port())
    } else if let Ok(addr) = trimmed.parse::<std::net::IpAddr>() {
        // A bare IPv6 literal such as `fe80::1` contains colons but no port, so the
        // `rsplit_once(':')` below would read `1` as the port and `fe80:` as the
        // host. Recognising it as an address first is the only way to tell the two
        // apart.
        (addr.to_string(), preferred_port)
    } else if let Some((host, port)) = trimmed.rsplit_once(':') {
        if let Ok(parsed_port) = port.parse::<u16>() {
            (host.to_string(), parsed_port)
        } else {
            (trimmed.to_string(), preferred_port)
        }
    } else {
        (trimmed.to_string(), preferred_port)
    };

    // An IPv6 host has to be bracketed or the result is not a parseable socket
    // address: `::1` plus `:41234` is `::1:41234`, which reads as an address with
    // no port. The connect site used to `parse().unwrap()` these, so every IPv6
    // receiver panicked the sender's supervisor thread instead of connecting.
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host
    };

    let mut candidates = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for port in std::iter::once(base_port)
        .chain(hifi_core::ports::DEFAULT_AUDIO..=hifi_core::ports::AUDIO_SCAN_END)
    {
        if !seen.insert(port) {
            continue;
        }
        candidates.push(format!("{host}:{port}"));
    }
    candidates
}

/// Global WASAPI bypass state: the background capture thread's stop flag and join handle.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
static WASAPI_RUNNING: std::sync::Mutex<Option<Arc<AtomicBool>>> = std::sync::Mutex::new(None);

#[derive(Clone, Default, serde::Serialize)]
struct NativeAudioSession {
    active: bool,
    pin: String,
    format: String,
    transport: String,
}

static NATIVE_AUDIO_SESSION: std::sync::Mutex<Option<NativeAudioSession>> =
    std::sync::Mutex::new(None);

#[tauri::command]
fn get_native_audio_state() -> NativeAudioSession {
    NATIVE_AUDIO_SESSION
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

use hkdf::Hkdf;
use sha2::Sha256;

/// OPT-4: Start a WASAPI Exclusive Mode loopback capture.
/// Opens the default Windows output device in loopback mode (bit-perfect, bypassing the mixer),
/// serialises the raw f32 PCM into our UDP packet format, and sends it to the hifi-server on
/// 127.0.0.1:41234 (which the server already listens to and forwards to Android receivers).

/// Volume is controlled via the Android app or physical amplifier — Windows volume slider has no
/// effect on the captured stream.
struct PacketCache {
    buffer: Vec<Option<(u64, Vec<u8>)>>,
}
impl PacketCache {
    fn new() -> Self {
        Self {
            buffer: vec![None; 2048],
        }
    }
    /// Store a copy of `pkt` in the slot for `seq`, reusing whatever allocation
    /// that slot is already holding.
    ///
    /// RT-06: the caller used to pass `packet.clone()`. That allocated a fresh
    /// `Vec` for every packet sent — around 840 a second over UDP at 48 kHz —
    /// and then dropped the slot's previous `Vec`, which was almost always the
    /// same size. Two allocator operations per packet to move bytes between two
    /// buffers that both already existed. This runs on the network thread rather
    /// than the audio thread, so the cost is throughput rather than a click, but
    /// it happens while holding the cache's write lock, which the NACK responder
    /// thread blocks on to service retransmits.
    fn insert(&mut self, seq: u64, pkt: &[u8]) {
        let slot = &mut self.buffer[(seq % 2048) as usize];
        match slot {
            Some((slot_seq, buf)) => {
                *slot_seq = seq;
                buf.clear();
                buf.extend_from_slice(pkt);
            }
            // First time through this slot there is nothing to reuse.
            None => *slot = Some((seq, pkt.to_vec())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AutoTuneDecision {
    format_flag: u8,
    opus_chunk_frames: usize,
    opus_bitrate: u32,
}

#[derive(Debug, Clone)]
struct AutoTuneController {
    opus_latched: bool,
    frame_tier: u8,
    bitrate_reduced: bool,
    rf_bad_since_ms: Option<u64>,
    rf_clean_since_ms: Option<u64>,
    tier_up_since_ms: Option<u64>,
    tier_down_since_ms: Option<u64>,
    bitrate_bad_since_ms: Option<u64>,
    bitrate_clean_since_ms: Option<u64>,
}

impl AutoTuneController {
    fn new() -> Self {
        Self {
            opus_latched: false,
            frame_tier: 0,
            bitrate_reduced: false,
            rf_bad_since_ms: None,
            rf_clean_since_ms: None,
            tier_up_since_ms: None,
            tier_down_since_ms: None,
            bitrate_bad_since_ms: None,
            bitrate_clean_since_ms: None,
        }
    }

    /// Evaluate optimal format, Opus frame aggregation (`5 / 10 / 20 ms`), and bitrate with
    /// zero compromise for solo (`<= 1`) and clean small groups (`2..=4`), scaling Wi-Fi airtime
    /// dynamically by frame size before ever touching audio bitrate.
    fn evaluate(
        &mut self,
        format_str: &str,
        active_rx: usize,
        worst_jitter_ms: u16,
        nack_rate_per_s: f64,
        now_ms: u64,
    ) -> AutoTuneDecision {
        let mild_rf = worst_jitter_ms > 40 || nack_rate_per_s > 2.5;
        let heavy_rf = worst_jitter_ms >= 65 || nack_rate_per_s > 8.0;
        let clean_rf = worst_jitter_ms <= 32 && nack_rate_per_s < 0.5;

        let format_flag = match format_str {
            "auto" => {
                if active_rx >= 5 {
                    self.opus_latched = true;
                    self.rf_bad_since_ms = None;
                    self.rf_clean_since_ms = None;
                } else if mild_rf {
                    self.rf_clean_since_ms = None;
                    let since = *self.rf_bad_since_ms.get_or_insert(now_ms);
                    if now_ms.saturating_sub(since) >= 2_000 {
                        self.opus_latched = true;
                    }
                } else {
                    self.rf_bad_since_ms = None;
                    if self.opus_latched && active_rx <= 4 && clean_rf {
                        let since = *self.rf_clean_since_ms.get_or_insert(now_ms);
                        if now_ms.saturating_sub(since) >= 10_000 {
                            self.opus_latched = false;
                        }
                    } else {
                        self.rf_clean_since_ms = None;
                    }
                }
                if self.opus_latched { 5u8 } else { 4u8 }
            }
            "float64" => 3u8,
            "int24" => 4u8,
            "int16" => 0u8,
            "opus" | "opus_lowlatency" => 5u8,
            "flac" => 6u8,
            "int32" => 2u8,
            _ => 1u8,
        };

        let wanted_tier = if active_rx >= 9 || heavy_rf {
            2
        } else {
            u8::from(active_rx >= 5 || mild_rf)
        };

        if wanted_tier > self.frame_tier {
            self.tier_down_since_ms = None;
            let count_driven =
                (wanted_tier == 2 && active_rx >= 9) || (wanted_tier == 1 && active_rx >= 5);
            if count_driven {
                self.frame_tier = wanted_tier;
                self.tier_up_since_ms = None;
            } else {
                let since = *self.tier_up_since_ms.get_or_insert(now_ms);
                if now_ms.saturating_sub(since) >= 2_000 {
                    self.frame_tier = wanted_tier;
                    self.tier_up_since_ms = None;
                }
            }
        } else if wanted_tier < self.frame_tier {
            self.tier_up_since_ms = None;
            let since = *self.tier_down_since_ms.get_or_insert(now_ms);
            if now_ms.saturating_sub(since) >= 3_000 {
                self.frame_tier = wanted_tier;
                self.tier_down_since_ms = None;
            }
        } else {
            self.tier_up_since_ms = None;
            self.tier_down_since_ms = None;
        }

        let opus_chunk_frames = match self.frame_tier {
            0 => 240, // 5 ms (solo / clean small groups)
            1 => 480, // 10 ms (-50% Wi-Fi TX pps)
            _ => 960, // 20 ms (-75% Wi-Fi TX pps)
        };

        if nack_rate_per_s > 12.0 {
            self.bitrate_clean_since_ms = None;
            let since = *self.bitrate_bad_since_ms.get_or_insert(now_ms);
            if now_ms.saturating_sub(since) >= 3_000 {
                self.bitrate_reduced = true;
            }
        } else {
            self.bitrate_bad_since_ms = None;
            if self.bitrate_reduced && nack_rate_per_s < 2.0 {
                let since = *self.bitrate_clean_since_ms.get_or_insert(now_ms);
                if now_ms.saturating_sub(since) >= 10_000 {
                    self.bitrate_reduced = false;
                }
            } else {
                self.bitrate_clean_since_ms = None;
            }
        }

        let is_low_latency = format_str == "opus_lowlatency";
        let opus_bitrate = match (is_low_latency, self.bitrate_reduced) {
            (true, true) => 192_000,
            (false, false) => 320_000,
            (true, false) | (false, true) => 256_000,
        };

        AutoTuneDecision {
            format_flag,
            opus_chunk_frames,
            opus_bitrate,
        }
    }
}

#[derive(Clone, Copy)]
struct NativeMeterFrame {
    rms_l: f32,
    rms_r: f32,
    peak_l: f32,
    peak_r: f32,
    wave_l: [f32; 64],
    wave_r: [f32; 64],
    format_flag: u8,
    opus_chunk_frames: usize,
    opus_bitrate: u32,
    active_rx: usize,
}

fn describe_stream_telemetry(
    format_flag: u8,
    sample_rate: u32,
    opus_chunk_frames: usize,
    opus_bitrate: u32,
) -> (&'static str, String, u32, u32) {
    let sr = if format_flag == 5 {
        48_000
    } else {
        sample_rate.max(1)
    };
    match format_flag {
        5 => {
            let chunk_ms = ((opus_chunk_frames as u64 * 1000) / 48_000).max(5) as u32;
            let kbps = (opus_bitrate / 1000).max(64);
            (
                "opus",
                format!("Opus {chunk_ms}ms · {kbps}k"),
                kbps,
                chunk_ms,
            )
        }
        6 => (
            "flac",
            format!("FLAC · {} kHz", sr / 1000),
            (sr * 2 * 16) / 1000,
            20,
        ),
        4 => (
            "int24",
            format!("24-Bit PCM · {} kHz", sr / 1000),
            (sr * 2 * 24) / 1000,
            5,
        ),
        3 => (
            "float64",
            format!("64-Bit Float · {} kHz", sr / 1000),
            (sr * 2 * 64) / 1000,
            5,
        ),
        2 => (
            "int32",
            format!("32-Bit PCM · {} kHz", sr / 1000),
            (sr * 2 * 32) / 1000,
            5,
        ),
        1 => (
            "float32",
            format!("32-Bit Float · {} kHz", sr / 1000),
            (sr * 2 * 32) / 1000,
            5,
        ),
        _ => (
            "int16",
            format!("16-Bit PCM · {} kHz", sr / 1000),
            (sr * 2 * 16) / 1000,
            5,
        ),
    }
}

fn scaled_desktop_group_delay_ms(active_count: usize, worst_jitter_ms: u16) -> u16 {
    if active_count <= 1 {
        return 0;
    }
    let floor = match active_count {
        2..=4 => 16,
        5..=8 => 22,
        _ => 28,
    };
    worst_jitter_ms.clamp(floor, 180)
}

#[tauri::command]
async fn start_native_audio(
    window: tauri::AppHandle,
    pin: String,
    format: String,
    transport: String,
    key_hex: Option<String>,
    _source_type: Option<String>,
    _source_pid: Option<u32>,
) -> Result<String, String> {
    debug_log(&format!(
        "Invoked start_native_audio: pin={pin} format={format} transport={transport}"
    ));
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

        // Prevent double-start
        let stop_flag = {
            let mut guard = WASAPI_RUNNING.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(flag) = guard.as_ref() {
                if flag.load(Ordering::Relaxed) {
                    return Ok("WASAPI bypass already running".to_string());
                }
            }
            let sf = Arc::new(AtomicBool::new(true));
            *guard = Some(sf.clone());
            sf
        };

        let session = NativeAudioSession {
            active: true,
            pin: pin.clone(),
            format: format.clone(),
            transport: transport.clone(),
        };
        if let Ok(mut sg) = NATIVE_AUDIO_SESSION.lock() {
            *sg = Some(session.clone());
        }
        let _ = window.emit("native-audio-state", session);

        let pin_clone = pin.clone();
        std::thread::spawn(move || {
            // RT-02: this thread used to raise itself to `THREAD_PRIORITY_TIME_CRITICAL`
            // (and `SCHED_FIFO` 63/99 on the other platforms) before doing anything
            // else. It is a supervisor: it opens a device, builds a stream, and then
            // spends the rest of its life in `sleep(100ms)`. The capture callback runs
            // on a thread cpal creates for the stream, which inherits none of this.
            // So the deadline-bound code ran at default priority while a thread that
            // wakes ten times a second outranked everything on the machine. The
            // promotion now happens inside the callback — see `RtPromoter` below.
            let pin = pin_clone;
            let format_str = format.clone();

            // Notify local hifi-server to open the room for this PIN
            if !pin.is_empty() {
                for sig_port in hifi_core::ports::CONTROL_HTTP_CANDIDATES {
                    if let Ok(mut stream) =
                        std::net::TcpStream::connect(format!("127.0.0.1:{}", sig_port))
                    {
                        use std::io::Write;
                        let _ =
                            stream.set_write_timeout(Some(std::time::Duration::from_millis(200)));
                        let req = format!(
                            "GET /api/open_room?pin={} HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
                            pin, sig_port
                        );
                        let _ = stream.write_all(req.as_bytes());
                        break;
                    }
                }
            }

            loop {
                if !stop_flag.load(Ordering::Relaxed) {
                    break;
                }
                let stream_error_flag = Arc::new(AtomicBool::new(false));
                let stream_error_clone = stream_error_flag.clone();
                let loop_run_flag = Arc::new(AtomicBool::new(true));

                let host = cpal::default_host();

                // Default output device in loopback captures what's actually playing.
                let device = match host.default_output_device() {
                    Some(d) => d,
                    None => {
                        log::warn!("OPT-4: No default output device found, waiting 1s...");
                        debug_log("No default output device found!");
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        continue;
                    }
                };

                let default_config = match device.default_output_config() {
                    Ok(c) => c,
                    Err(e) => {
                        log::warn!("OPT-4: No output config: {}, waiting 1s...", e);
                        debug_log(&format!("No output config: {e}"));
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        continue;
                    }
                };

                log::info!(
                    "OPT-4: WASAPI loopback opened — {:?} @ {:?} Hz, {:?} ch",
                    device
                        .description()
                        .map_or_default(|d| d.name().to_string()),
                    default_config.sample_rate(),
                    default_config.channels()
                );

                let loopback_target = format!("127.0.0.1:{}", hifi_core::ports::DEFAULT_AUDIO);
                let mut target_ip = loopback_target.clone();
                let explicit_user_target = !pin.is_empty() && pin != "auto" && pin.contains('.');
                let server_relay_active =
                    std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

                // Only use PIN as an IP if it actually looks like an IP address.
                // Ignore room PINs.
                if explicit_user_target {
                    target_ip = pin.to_string();
                } else {
                    log::info!("Scanning for receivers...");
                    if let Ok(mdns) = mdns_sd::ServiceDaemon::new() {
                        // S0-4: one shared constant. This site and the receiver's used to
                        // hold different literals, each with a comment claiming they
                        // agreed.
                        let service_type = hifi_core::MDNS_SERVICE_TYPE;
                        if let Ok(receiver) = mdns.browse(service_type) {
                            let start_time = std::time::Instant::now();
                            while start_time.elapsed().as_millis() < 1500 {
                                // 1.5s timeout
                                if let Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) =
                                    receiver.recv_timeout(std::time::Duration::from_millis(100))
                                    && let Some(addr) = info.get_addresses().iter().next()
                                {
                                    target_ip = hifi_core::net::join_host_port(
                                        &addr.to_string(),
                                        hifi_core::ports::DEFAULT_AUDIO,
                                    );
                                    log::info!("Discovered mDNS receiver: {}", target_ip);
                                    break;
                                }
                            }
                        }
                    }

                    // Fallback to signaling server if mDNS failed (e.g., across subnets)
                    if target_ip == loopback_target {
                        let pin_query = if explicit_user_target || pin.is_empty() || pin == "auto" {
                            String::new()
                        } else {
                            format!("?pin={}", pin.trim())
                        };
                        for sig_port in hifi_core::ports::CONTROL_HTTP_CANDIDATES {
                            if let Ok(mut stream) =
                                std::net::TcpStream::connect(format!("127.0.0.1:{}", sig_port))
                            {
                                use std::io::{Read, Write};
                                let _ = stream
                                    .set_read_timeout(Some(std::time::Duration::from_millis(500)));
                                let req = format!(
                                    "GET /api/listeners{} HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
                                    pin_query, sig_port
                                );
                                let _ = stream.write_all(req.as_bytes());
                                let mut resp = String::new();
                                if stream.read_to_string(&mut resp).is_ok() {
                                    if let Some(json_start) = resp.find("\r\n\r\n") {
                                        let json_str = &resp[json_start + 4..];
                                        if let Ok(json) =
                                            serde_json::from_str::<serde_json::Value>(json_str)
                                        {
                                            server_relay_active.store(true, Ordering::Relaxed);
                                            if let Some(listeners) =
                                                json.get("listeners").and_then(|l| l.as_array())
                                            {
                                                if let Some(first) =
                                                    listeners.first().and_then(|f| f.as_str())
                                                {
                                                    let (host, port) =
                                                        hifi_core::net::split_host_port(first);
                                                    target_ip = hifi_core::net::join_host_port(
                                                        host,
                                                        port.unwrap_or(
                                                            hifi_core::ports::DEFAULT_AUDIO,
                                                        ),
                                                    );
                                                    log::info!(
                                                        "Discovered signaling receiver: {}",
                                                        target_ip
                                                    );
                                                    break;
                                                }
                                            }
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                let transport_str = transport.clone();
                let use_udp = transport_str != "tcp";

                let udp_socket = if use_udp {
                    let s = std::net::UdpSocket::bind(format!(
                        "0.0.0.0:{}",
                        hifi_core::ports::DEFAULT_AUDIO
                    ))
                    .or_else(|_| std::net::UdpSocket::bind("0.0.0.0:0"))
                    .ok();
                    if let Some(sock) = &s {
                        match sock.try_clone() {
                            Ok(dup) => {
                                let socket2_sock = socket2::Socket::from(dup);
                                let _ = socket2_sock.set_tos(0xB8); // DSCP Expedited Forwarding
                                let _ = socket2_sock.set_send_buffer_size(2 * 1024 * 1024);
                                let _ = socket2_sock.set_recv_buffer_size(2 * 1024 * 1024);
                            }
                            Err(e) => log::warn!("Could not tune UDP socket options: {e}"),
                        }
                    }
                    if let Some(ref sock) = s {
                        let _ = sock.set_broadcast(true);
                    }
                    s
                } else {
                    None
                };

                // S3-3: the RTCP port has to follow the audio socket, because the
                // audio socket does not always get the port it asked for. When
                // 41234 is taken — a receiver running on this same host, or a
                // second sender — the bind above silently falls back to an
                // ephemeral port, and the receiver derives the NACK port from the
                // source port it sees. A hardcoded 41235 listener therefore heard
                // nothing at all in exactly the case where retransmits matter
                // most, and the receiver's NACKs went to a port belonging to
                // whoever else was holding 41234.
                let owns_audio_port = udp_socket.as_ref().is_some_and(|sock| {
                    sock.local_addr()
                        .is_ok_and(|a| a.port() == hifi_core::ports::DEFAULT_AUDIO)
                });
                let rtcp_port = udp_socket.as_ref().map_or(
                    hifi_core::ports::rtcp_for(hifi_core::ports::DEFAULT_AUDIO),
                    |sock| {
                        sock.local_addr().map_or(
                            hifi_core::ports::rtcp_for(hifi_core::ports::DEFAULT_AUDIO),
                            |a| hifi_core::ports::rtcp_for(a.port()),
                        )
                    },
                );

                let tcp_stream = if !use_udp {
                    let mut connected_stream = None;
                    debug_log(&format!("Attempting TCP connection to {target_ip}"));
                    for candidate in
                        build_receiver_tcp_candidates(&target_ip, hifi_core::ports::DEFAULT_AUDIO)
                    {
                        debug_log(&format!("Trying candidate: {candidate}"));

                        // `candidate.parse::<SocketAddr>().unwrap()` used to stand
                        // here. Anything that is not a numeric address with a port
                        // panicked this thread rather than failing the probe: a
                        // hostname (`myphone.local`), an mDNS name, and — before the
                        // bracketing fix in `build_receiver_tcp_candidates` — every
                        // IPv6 receiver. `to_socket_addrs` resolves names instead,
                        // and a name that does not resolve is now just a candidate
                        // that did not work.
                        use std::net::ToSocketAddrs;
                        let resolved = match candidate.to_socket_addrs() {
                            Ok(addrs) => addrs,
                            Err(e) => {
                                log::debug!("OPT-4: cannot resolve {}: {}", candidate, e);
                                debug_log(&format!("Unresolvable candidate {candidate}: {e}"));
                                continue;
                            }
                        };

                        let mut probe = None;
                        let mut last_err = None;
                        for addr in resolved {
                            match std::net::TcpStream::connect_timeout(
                                &addr,
                                std::time::Duration::from_millis(800),
                            ) {
                                Ok(s) => {
                                    probe = Some(s);
                                    break;
                                }
                                Err(e) => last_err = Some(e),
                            }
                        }

                        match probe {
                            Some(s) => {
                                debug_log(&format!("Connected to: {candidate}"));
                                connected_stream = Some(s);
                                target_ip = candidate;
                                break;
                            }
                            None => {
                                let detail = last_err.map_or_else(
                                    || "no addresses resolved".to_string(),
                                    |e| e.to_string(),
                                );
                                log::debug!("OPT-4: TCP probe to {} failed: {}", candidate, detail);
                                debug_log(&format!("Failed candidate {candidate}: {detail}"));
                            }
                        }
                    }
                    match connected_stream {
                        Some(s) => {
                            let _ = s.set_nodelay(true); // Disable Nagle's algorithm for low latency
                            Some(s)
                        }
                        None => {
                            log::error!("OPT-4: TCP connection failed to {}", target_ip);
                            debug_log("ALL TCP connections failed!");
                            // Retry after waiting, user might not have app open yet
                            std::thread::sleep(std::time::Duration::from_secs(1));
                            continue;
                        }
                    }
                } else {
                    None
                };

                let sample_rate = default_config.sample_rate();
                let channels = default_config.channels() as usize;

                let wanted_fixed_frames = match default_config.buffer_size() {
                    cpal::SupportedBufferSize::Range { min, max } => {
                        let target = (sample_rate / 200).max(128);
                        Some(target.clamp(*min, *max))
                    }
                    cpal::SupportedBufferSize::Unknown => None,
                };
                let mut config: cpal::StreamConfig = default_config.into();
                config.buffer_size =
                    wanted_fixed_frames.map_or(cpal::BufferSize::Default, cpal::BufferSize::Fixed);

                let opus_is_low_latency = format_str == "opus_lowlatency";
                let base_opus_bitrate: u32 = if opus_is_low_latency {
                    256_000
                } else {
                    320_000
                };

                // Emit initial live tracking frequency + format telemetry to the UI
                let _ = window.emit("live-sample-rate", sample_rate);
                let (meter_tx, meter_rx) = crossbeam_channel::bounded::<NativeMeterFrame>(2);
                {
                    let stop_meter = loop_run_flag.clone();
                    let win_meter = window.clone();
                    let sr_meter = sample_rate;
                    std::thread::spawn(move || {
                        let mut last_tele: Option<(u8, usize, u32, usize)> = None;
                        while stop_meter.load(Ordering::Relaxed) {
                            match meter_rx.recv_timeout(std::time::Duration::from_millis(200)) {
                                Ok(mut frame) => {
                                    while let Ok(newer) = meter_rx.try_recv() {
                                        frame = newer;
                                    }
                                    let _ = win_meter.emit(
                                        "native-audio-meters",
                                        serde_json::json!({
                                            "rmsL": frame.rms_l,
                                            "rmsR": frame.rms_r,
                                            "peakL": frame.peak_l,
                                            "peakR": frame.peak_r,
                                            "waveL": frame.wave_l.as_slice(),
                                            "waveR": frame.wave_r.as_slice(),
                                        }),
                                    );
                                    let sig = (
                                        frame.format_flag,
                                        frame.opus_chunk_frames,
                                        frame.opus_bitrate,
                                        frame.active_rx,
                                    );
                                    if last_tele != Some(sig) {
                                        last_tele = Some(sig);
                                        let (fmt_key, fmt_label, bitrate_kbps, chunk_ms) =
                                            describe_stream_telemetry(
                                                frame.format_flag,
                                                sr_meter,
                                                frame.opus_chunk_frames,
                                                frame.opus_bitrate,
                                            );
                                        let effective_sr = if frame.format_flag == 5 {
                                            48_000
                                        } else {
                                            sr_meter
                                        };
                                        let _ = win_meter.emit(
                                            "live-stream-telemetry",
                                            serde_json::json!({
                                                "sampleRateHz": effective_sr,
                                                "formatTag": frame.format_flag,
                                                "format": fmt_key,
                                                "formatLabel": fmt_label,
                                                "bitrateKbps": bitrate_kbps,
                                                "chunkMs": chunk_ms,
                                                "activeReceivers": frame.active_rx,
                                            }),
                                        );
                                    }
                                }
                                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                            }
                        }
                    });
                }

                let seq = Arc::new(std::sync::atomic::AtomicU64::new(0));
                // CRYPTO-02: the SSRC is what separates one session's keystream
                // from another's — it salts the per-session HKDF and sits in every
                // nonce — so it has to be uniform over the full 32 bits. It used to
                // be `SystemTime::now().subsec_nanos()`, which is at most ~30 bits,
                // is not uniform over even those, and on Windows advances in
                // 100 ns ticks from a clock two broadcasts started together will
                // read within a few ticks of each other. A CSPRNG draw costs one
                // syscall once per stream.
                let ssrc: u32 = {
                    let mut b = [0u8; 4];
                    match getrandom::getrandom(&mut b) {
                        Ok(()) => u32::from_le_bytes(b),
                        // Failing closed would mean refusing to broadcast because
                        // the OS entropy source is unavailable, which it is not on
                        // any supported platform; the time-based value is what this
                        // used to be unconditionally.
                        Err(e) => {
                            log::warn!("SSRC: getrandom failed ({e}), falling back to the clock");
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .subsec_nanos()
                        }
                    }
                };
                let seq_clone = seq.clone();

                let tcp_arc = Arc::new(std::sync::Mutex::new(tcp_stream));
                let _tcp_clone = tcp_arc.clone();
                let stop = loop_run_flag.clone();

                // --- SPSC Lock-Free Network Queue ---
                // Keep queue depth tight (~64 frames = 320 ms @ 5 ms Opus) so transient Wi-Fi
                // stalls drop stale audio cleanly rather than stacking seconds of lag.
                let (tx, rx) = crossbeam_channel::bounded::<(u64, Vec<u8>)>(64);

                let (pool_tx, pool_rx) = crossbeam_channel::bounded::<Vec<u8>>(192);
                for _ in 0..128 {
                    let _ = pool_tx.try_send(Vec::with_capacity(1500));
                }
                let pool_tx_net = pool_tx.clone();

                let packet_cache = std::sync::Arc::new(std::sync::RwLock::new(PacketCache::new()));
                let tx_clone = tx.clone();

                // Phase 1: PTP-Lite UDP Server removed.
                // The receiver now uses a jitter buffer to handle timing and drift without external clock sync.

                let format_str = format_str.clone();

                let key_bytes_static = if let Some(hex) = key_hex.as_ref() {
                    let mut b = [0u8; 32];
                    if hex.len() == 64 {
                        for i in 0..32 {
                            if let Ok(v) = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16) {
                                b[i] = v;
                            }
                        }
                    }
                    Some(b)
                } else {
                    None
                };

                let normalized_target =
                    build_receiver_tcp_candidates(&target_ip, hifi_core::ports::DEFAULT_AUDIO)
                        .into_iter()
                        .next()
                        .unwrap_or_else(|| {
                            hifi_core::net::join_host_port(
                                hifi_core::net::host_of(&target_ip),
                                hifi_core::ports::DEFAULT_AUDIO,
                            )
                        });
                // `.parse().unwrap()` used to stand here, and it panicked this
                // thread on anything that was not already a numeric address with a
                // port — a hostname, an mDNS name, `myphone.local`. The TCP
                // connect path a few lines up was fixed for exactly this and this
                // site was missed. Resolve names, and treat an unresolvable target
                // as a failed start rather than a crash.
                use std::net::ToSocketAddrs;
                let Some(target_addr) = normalized_target
                    .to_socket_addrs()
                    .ok()
                    .and_then(|mut addrs| addrs.next())
                else {
                    log::error!(
                        "Receiver target {normalized_target:?} does not resolve; not streaming"
                    );
                    debug_log(&format!(
                        "Unresolvable receiver target: {normalized_target}"
                    ));
                    return;
                };
                let initial_registry = if explicit_user_target {
                    hifi_core::receivers::ReceiverRegistry::with_pinned(target_addr)
                } else if target_ip != loopback_target {
                    let mut reg = hifi_core::receivers::ReceiverRegistry::new();
                    reg.sync_discovered(&[target_addr]);
                    reg
                } else {
                    hifi_core::receivers::ReceiverRegistry::new()
                };
                let active_receiver_count = std::sync::Arc::new(
                    std::sync::atomic::AtomicUsize::new(initial_registry.len()),
                );
                let active_receiver_count_beacon = active_receiver_count.clone();
                let active_receiver_count_poller = active_receiver_count.clone();
                let active_receiver_count_capture = active_receiver_count.clone();
                let rf_worst_jitter_ms = std::sync::Arc::new(std::sync::atomic::AtomicU16::new(14));
                let rf_worst_jitter_poller = rf_worst_jitter_ms.clone();
                let rf_worst_jitter_recv = rf_worst_jitter_ms.clone();
                let rf_worst_jitter_capture = rf_worst_jitter_ms.clone();
                let rf_nack_rate_tenths = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
                let rf_nack_rate_poller = rf_nack_rate_tenths.clone();
                let rf_nack_rate_capture = rf_nack_rate_tenths.clone();

                // Only broadcast HIFI_BROADCASTER from desktop when desktop itself owns port 41234
                // (standalone mode without hifi-server), backing off to 5s once receivers connect.
                if owns_audio_port {
                    let is_running_beacon = loop_run_flag.clone();
                    std::thread::spawn(move || {
                        if let Ok(beacon_socket) = std::net::UdpSocket::bind("0.0.0.0:0") {
                            let _ = beacon_socket.set_broadcast(true);
                            let port = hifi_core::ports::DEFAULT_AUDIO;
                            let universal_dest = format!("255.255.255.255:{port}");
                            while is_running_beacon.load(std::sync::atomic::Ordering::Relaxed) {
                                let _ = beacon_socket.send_to(b"HIFI_BROADCASTER", &universal_dest);

                                if let Ok(ifaces) = if_addrs::get_if_addrs() {
                                    for iface in ifaces {
                                        if iface.is_loopback() {
                                            continue;
                                        }
                                        if let if_addrs::IfAddr::V4(v4) = iface.addr {
                                            let ip_u32 = u32::from(v4.ip);
                                            let mask_u32 = u32::from(v4.netmask);
                                            let bcast = std::net::Ipv4Addr::from(
                                                (ip_u32 & mask_u32) | !mask_u32,
                                            );
                                            let _ = beacon_socket.send_to(
                                                b"HIFI_BROADCASTER",
                                                std::net::SocketAddrV4::new(bcast, port),
                                            );
                                        }
                                    }
                                }

                                let _ = beacon_socket
                                    .send_to(b"HIFI_BROADCASTER", format!("192.168.43.1:{port}"));
                                let _ = beacon_socket
                                    .send_to(b"HIFI_BROADCASTER", format!("192.168.137.1:{port}"));

                                let has_rx =
                                    active_receiver_count_beacon.load(Ordering::Relaxed) > 0;
                                let sleep_ms = if has_rx { 5000 } else { 1000 };
                                std::thread::sleep(std::time::Duration::from_millis(sleep_ms));
                            }
                        }
                    });
                }
                let dynamic_target_addrs =
                    std::sync::Arc::new(std::sync::RwLock::new(initial_registry));
                // The last state pushed to the UI, so the event fires on transitions
                // rather than 375 times a second.
                let link_state = std::sync::Arc::new(std::sync::Mutex::new((
                    hifi_core::receivers::LinkState::Connecting,
                    0usize,
                )));
                let emit_link_state = {
                    let window = window.clone();
                    let link_state = link_state.clone();
                    move |registry: &hifi_core::receivers::ReceiverRegistry| {
                        let next = registry.state();
                        let heard = registry.heard_count();
                        let mut guard = match link_state.lock() {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                        if *guard != (next, heard) {
                            *guard = (next, heard);
                            let _ = window.emit(
                                "stream-link-state",
                                serde_json::json!({
                                    "state": next.as_str(),
                                    "receivers": heard,
                                    "targets": registry.len(),
                                }),
                            );
                        }
                    }
                };
                if let Ok(g) = dynamic_target_addrs.read() {
                    let _ = window.emit(
                        "stream-link-state",
                        serde_json::json!({
                            "state": g.state().as_str(),
                            "receivers": g.heard_count(),
                            "targets": g.len(),
                        }),
                    );
                }

                // ECDH Ephemeral Key Exchange
                let mut ecdh_public_key = [0u8; 32];
                let key_bytes = if let Some(static_kb) = key_bytes_static {
                    use x25519_dalek::{PublicKey, StaticSecret};

                    let mut secret_bytes = [0u8; 32];
                    let _ = getrandom::getrandom(&mut secret_bytes);
                    let secret = StaticSecret::from(secret_bytes);
                    let public = PublicKey::from(&secret);
                    ecdh_public_key.copy_from_slice(public.as_bytes());

                    let mut derived_key = None;

                    if !use_udp {
                        if let Ok(mut stream_guard) = tcp_arc.lock() {
                            if let Some(ref mut stream) = *stream_guard {
                                use std::io::{Read, Write};
                                let _ = stream
                                    .set_read_timeout(Some(std::time::Duration::from_millis(2000)));
                                let mut init_pkt = vec![0xFF, 0x02];
                                init_pkt.extend_from_slice(&ecdh_public_key);
                                if stream.write_all(&init_pkt).is_ok() {
                                    let mut resp = [0u8; 34];
                                    if stream.read_exact(&mut resp).is_ok()
                                        && resp[0] == 0xFF
                                        && resp[1] == 0x03
                                    {
                                        let mut peer_pub = [0u8; 32];
                                        peer_pub.copy_from_slice(&resp[2..34]);
                                        let shared =
                                            secret.diffie_hellman(&PublicKey::from(peer_pub));

                                        let hk = Hkdf::<Sha256>::new(
                                            Some(&static_kb),
                                            shared.as_bytes(),
                                        );
                                        let mut final_key = [0u8; 32];
                                        // HKDF-Expand can only fail on an absurd
                                        // output length, which 32 is not — but a
                                        // key derivation is not worth aborting the
                                        // process over either way.
                                        if hk
                                            .expand(b"hifi-audio-stream-key", &mut final_key)
                                            .is_ok()
                                        {
                                            derived_key = Some(final_key);
                                            log::info!("ECDH TCP Handshake Complete");
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        // UDP ECDH: Blast INIT packets with pubkey until we receive an INIT_ACK
                        if let Some(ref sock) = udp_socket {
                            let _ =
                                sock.set_read_timeout(Some(std::time::Duration::from_millis(50)));
                            let mut init_pkt = vec![0xFF, 0x02];
                            init_pkt.extend_from_slice(&ecdh_public_key);

                            let mut attempts = 0;
                            while attempts < 40 {
                                if let Ok(targets) = dynamic_target_addrs.read() {
                                    for current_target in targets.addrs() {
                                        let _ = sock.send_to(&init_pkt, current_target);
                                    }
                                }
                                let mut buf = [0u8; 1024];
                                if let Ok((size, _)) = sock.recv_from(&mut buf) {
                                    if size >= 34 && buf[0] == 0xFF && buf[1] == 0x03 {
                                        let mut peer_pub = [0u8; 32];
                                        peer_pub.copy_from_slice(&buf[2..34]);
                                        let shared =
                                            secret.diffie_hellman(&PublicKey::from(peer_pub));

                                        let hk = Hkdf::<Sha256>::new(
                                            Some(&static_kb),
                                            shared.as_bytes(),
                                        );
                                        let mut final_key = [0u8; 32];
                                        if hk
                                            .expand(b"hifi-audio-stream-key", &mut final_key)
                                            .is_ok()
                                        {
                                            derived_key = Some(final_key);
                                        }
                                        break;
                                    }
                                }
                                attempts += 1;
                            }
                        }
                    }

                    derived_key.or(Some(static_kb))
                } else {
                    None
                };

                // NTP UDP PING/PONG Server
                let udp_recv = udp_socket.as_ref().and_then(|s| s.try_clone().ok());
                let stop_recv = stop.clone();
                let dynamic_target_recv = dynamic_target_addrs.clone();
                let active_receiver_count_recv = active_receiver_count.clone();
                let server_relay_ntp = server_relay_active.clone();
                let emit_link_recv = emit_link_state.clone();
                if let Some(sock) = udp_recv {
                    std::thread::spawn(move || {
                        if let Err(e) =
                            sock.set_read_timeout(Some(std::time::Duration::from_millis(100)))
                        {
                            log::warn!("NTP responder read timeout not set: {e}");
                        }
                        let mut buf = [0u8; 1024];
                        // The read timeout is 100 ms, so this thread is already the
                        // one waking regularly — expiry rides on it rather than
                        // costing a thread of its own.
                        let mut last_sweep = std::time::Instant::now();
                        while stop_recv.load(std::sync::atomic::Ordering::Relaxed) {
                            if last_sweep.elapsed() >= std::time::Duration::from_secs(1) {
                                last_sweep = std::time::Instant::now();
                                let relay_mode =
                                    !owns_audio_port && server_relay_ntp.load(Ordering::Relaxed);
                                if !relay_mode {
                                    if let Ok(mut g) = dynamic_target_recv.write() {
                                        for gone in g.expire(hifi_core::receivers::DEFAULT_TTL) {
                                            log::info!(
                                                "Receiver {gone} stopped answering; no longer sending it audio"
                                            );
                                        }
                                        emit_link_recv(&g);
                                    }
                                }
                            }
                            if let Ok((size, src)) = sock.recv_from(&mut buf) {
                                if size >= 10 && buf[0] == 0xFF && buf[1] == 0 {
                                    // A ping is the only evidence anything is
                                    // listening, so it is both the discovery and the
                                    // liveness signal.
                                    let mut worst_jitter: u16 = 14;
                                    let mut heard_count: usize = 1;
                                    if let Ok(mut addr_guard) = dynamic_target_recv.write() {
                                        if addr_guard.observe(src) {
                                            log::info!("Receiver {src} is listening");
                                        }
                                        let peer_jitter = u16::from_le_bytes([buf[2], buf[3]]);
                                        if peer_jitter > 0 {
                                            addr_guard.update_jitter(src, peer_jitter);
                                        }
                                        worst_jitter = addr_guard.max_heard_jitter_ms();
                                        heard_count = addr_guard.heard_count().max(1);
                                        active_receiver_count_recv
                                            .store(addr_guard.len(), Ordering::Relaxed);
                                        emit_link_recv(&addr_guard);
                                    }

                                    let active_count = active_receiver_count_recv
                                        .load(Ordering::Relaxed)
                                        .max(heard_count);
                                    rf_worst_jitter_recv.store(worst_jitter, Ordering::Relaxed);
                                    let group_delay_ms =
                                        scaled_desktop_group_delay_ms(heard_count, worst_jitter);
                                    let mut pong = [0u8; 32];
                                    pong[0] = 0xFF;
                                    pong[1] = 1;
                                    pong[2..4].copy_from_slice(
                                        &(active_count.min(u16::MAX as usize) as u16).to_le_bytes(),
                                    );
                                    pong[4..6].copy_from_slice(&group_delay_ms.to_le_bytes());
                                    pong[8..16].copy_from_slice(&buf[8..16]);

                                    let t2 = hifi_core::dsp::get_time_us();
                                    pong[16..24].copy_from_slice(&t2.to_le_bytes());
                                    let t3 = hifi_core::dsp::get_time_us();
                                    pong[24..32].copy_from_slice(&t3.to_le_bytes());

                                    let _ = sock.send_to(&pong, src);
                                }
                            }
                        }
                    });
                }

                // Background listener poller to pick up newly connected Android receivers
                let stop_poller = stop.clone();
                let dynamic_target_poller = dynamic_target_addrs.clone();
                let server_relay_poller = server_relay_active.clone();
                let emit_link_poller = emit_link_state;
                let poller_pin = pin.clone();
                let poller_explicit = explicit_user_target;
                std::thread::spawn(move || {
                    let pin_query =
                        if poller_explicit || poller_pin.is_empty() || poller_pin == "auto" {
                            String::new()
                        } else {
                            format!("?pin={}", poller_pin.trim())
                        };
                    while stop_poller.load(Ordering::Relaxed) {
                        for sig_port in hifi_core::ports::CONTROL_HTTP_CANDIDATES {
                            if let Ok(mut stream) =
                                std::net::TcpStream::connect(format!("127.0.0.1:{}", sig_port))
                            {
                                use std::io::{Read, Write};
                                let _ = stream
                                    .set_read_timeout(Some(std::time::Duration::from_millis(400)));
                                let req = format!(
                                    "GET /api/listeners{} HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
                                    pin_query, sig_port
                                );
                                let _ = stream.write_all(req.as_bytes());
                                let mut resp = String::new();
                                if stream.read_to_string(&mut resp).is_ok() {
                                    if let Some(json_start) = resp.find("\r\n\r\n") {
                                        let json_str = &resp[json_start + 4..];
                                        if let Ok(json) =
                                            serde_json::from_str::<serde_json::Value>(json_str)
                                        {
                                            server_relay_poller.store(true, Ordering::Relaxed);
                                            if let Some(listeners) =
                                                json.get("listeners").and_then(|l| l.as_array())
                                            {
                                                let mut new_addrs = Vec::new();
                                                for item in listeners {
                                                    if let Some(s) = item.as_str() {
                                                        let (host, port) =
                                                            hifi_core::net::split_host_port(s);
                                                        let cand = hifi_core::net::join_host_port(
                                                            host,
                                                            port.unwrap_or(
                                                                hifi_core::ports::DEFAULT_AUDIO,
                                                            ),
                                                        );
                                                        if let Ok(addr) =
                                                            cand.parse::<std::net::SocketAddr>()
                                                        {
                                                            new_addrs.push(addr);
                                                        }
                                                    }
                                                }
                                                if let Ok(mut guard) = dynamic_target_poller.write()
                                                {
                                                    guard.sync_discovered(&new_addrs);
                                                    if !owns_audio_port {
                                                        for addr in &new_addrs {
                                                            guard.observe(*addr);
                                                        }
                                                    }
                                                    active_receiver_count_poller
                                                        .store(guard.len(), Ordering::Relaxed);
                                                    emit_link_poller(&guard);
                                                }
                                            }
                                            if let Some(gs) = json.get("group_stats") {
                                                if let Some(wj) = gs
                                                    .get("worst_jitter_ms")
                                                    .and_then(|v| v.as_u64())
                                                {
                                                    rf_worst_jitter_poller.store(
                                                        wj.min(u16::MAX as u64) as u16,
                                                        Ordering::Relaxed,
                                                    );
                                                }
                                                if let Some(nr) = gs
                                                    .get("nack_rate_per_s")
                                                    .and_then(|v| v.as_f64())
                                                {
                                                    let tenths =
                                                        (nr.max(0.0) * 10.0).round() as u64;
                                                    rf_nack_rate_poller
                                                        .store(tenths, Ordering::Relaxed);
                                                }
                                            }
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(800));
                    }
                });

                // CRYPTO-02: one derivation for the whole stream, from this
                // sender's own SSRC — the same value receivers read off the wire
                // and derive from.
                let cipher = key_bytes
                    .as_ref()
                    .map(|k| hifi_core::packet::session_cipher(k, ssrc));

                // Pre-compute TPDF Noise Table (65536 entries) to avoid LCG inner-loop overhead
                let mut tpdf_table = vec![0f32; 65536];
                let mut lcg_state: u32 = 0x12345678;
                for i in 0..65536 {
                    lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                    let noise1 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                    lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                    let noise2 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                    tpdf_table[i] = noise1 - noise2;
                }
                let dither_idx = 0usize;

                let stop_net = loop_run_flag.clone();
                let dynamic_target_send = dynamic_target_addrs.clone();
                let packet_cache_net = packet_cache.clone();

                // RTCP XR NACK Listener Thread
                let stop_rtcp = loop_run_flag.clone();
                let packet_cache_rtcp = packet_cache.clone();
                if use_udp {
                    std::thread::spawn(move || {
                        if let Ok(rtcp_sock) =
                            std::net::UdpSocket::bind(format!("0.0.0.0:{rtcp_port}"))
                        {
                            // A failed timeout leaves the socket blocking, which
                            // would wedge this thread past `stop_rtcp` going false
                            // — a leaked thread, not a reason to abort the process.
                            if let Err(e) = rtcp_sock
                                .set_read_timeout(Some(std::time::Duration::from_millis(100)))
                            {
                                log::warn!("RTCP socket read timeout not set: {e}");
                            }
                            let mut buf = [0u8; 128];
                            while stop_rtcp.load(Ordering::Relaxed) {
                                if let Ok((size, src)) = rtcp_sock.recv_from(&mut buf) {
                                    if let Some(nack) =
                                        hifi_core::rtcp::NackPacket::decode(&buf[..size])
                                    {
                                        let seqs = nack.get_missing_sequences();
                                        if let Ok(cache) = packet_cache_rtcp.read() {
                                            for &miss_seq in &seqs {
                                                // FIX(B1): PacketCache::insert uses `seq % 2048` as the index,
                                                // so the retransmit lookup must do the same — O(1) instead of O(n).
                                                // The 16-bit NACK PID maps directly to the cache slot.
                                                let idx = (miss_seq as usize) % 2048;
                                                if let Some((s, p)) = &cache.buffer[idx] {
                                                    if (*s & 0xFFFF) as u16 == miss_seq {
                                                        let _ = rtcp_sock.send_to(p, src);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    });
                }

                std::thread::spawn(move || {
                    use std::io::Write;
                    let mut rt = hifi_core::rt_priority::RtPromoter::new(
                        hifi_core::rt_priority::ThreadRole::Audio,
                    );
                    while stop_net.load(Ordering::Relaxed) {
                        if let Some(outcome) = rt.ensure() {
                            log::info!(
                                "RT-02: Broadcaster network send thread promoted: {outcome:?}"
                            );
                        }
                        if let Ok((seq, mut packet)) =
                            rx.recv_timeout(std::time::Duration::from_millis(100))
                        {
                            if let Ok(mut cache) = packet_cache_net.write() {
                                cache.insert(seq, &packet);
                            }
                            // S1-1: stamped after the retransmit cache and before the
                            // socket, so `encode->transmit` covers the queue hop and
                            // the cache write — everything between the encoder
                            // finishing and the bytes leaving. The `write()` above is
                            // part of the sender's own latency and belongs inside the
                            // leg, not outside it.
                            {
                                let tracer = hifi_core::trace::global();
                                if tracer.is_armed() {
                                    tracer.stamp(
                                        seq,
                                        hifi_core::trace::Stage::Transmit,
                                        hifi_core::dsp::get_time_us(),
                                    );
                                }
                            }
                            if use_udp {
                                if let Some(ref sock) = udp_socket {
                                    let mut sent_any = false;
                                    if let Ok(targets) = dynamic_target_send.read() {
                                        let local_relay: std::net::SocketAddr = (
                                            std::net::Ipv4Addr::LOCALHOST,
                                            hifi_core::ports::DEFAULT_AUDIO,
                                        )
                                            .into();
                                        let use_local_relay = !explicit_user_target
                                            && (!owns_audio_port
                                                || (!server_relay_active.load(Ordering::Relaxed)
                                                    && targets.is_empty()));
                                        if use_local_relay {
                                            let _ = sock.send_to(&packet, local_relay);
                                            sent_any = true;
                                        } else {
                                            for current_target in targets.iter_addrs() {
                                                let _ = sock.send_to(&packet, current_target);
                                                sent_any = true;
                                            }
                                        }
                                    }
                                    let _ = sent_any;
                                } else {
                                    log::warn!("UDP socket missing while trying to send");
                                }
                            } else {
                                if let Ok(mut stream_guard) = tcp_arc.lock() {
                                    if let Some(ref mut stream) = *stream_guard {
                                        if stream.write_all(&packet).is_err() {
                                            log::error!("TCP connection broken");
                                            stop_net.store(false, Ordering::Relaxed);
                                            break;
                                        }
                                    }
                                }
                            }

                            // RT-06: hand the buffer back for the capture thread to
                            // refill. `try_send` because a full pool means the
                            // capture thread is behind, and dropping a spare buffer
                            // is the right response to that — never blocking here,
                            // which would stall the sender.
                            packet.clear();
                            let _ = pool_tx_net.try_send(packet);
                        }
                    }
                });

                let build_capture_stream = |cfg: &cpal::StreamConfig| {
                    let mut rt = hifi_core::rt_priority::RtPromoter::new(
                        hifi_core::rt_priority::ThreadRole::Audio,
                    );
                    let mut asrc = hifi_core::asrc::AsrcPllEngine::new(48000.0);
                    asrc.set_ratio(sample_rate as f32, 48000.0);
                    let mut opus_accumulator = Vec::<f32>::with_capacity(4096 * 4);
                    let mut opus_encoder = if format_str == "auto" || format_str.starts_with("opus")
                    {
                        hifi_core::codec::OpusEncoderWrapper::new(
                            48000,
                            base_opus_bitrate,
                            opus_is_low_latency,
                        )
                        .ok()
                    } else {
                        None
                    };
                    let mut last_opus_bitrate = base_opus_bitrate;
                    let mut flac_encoder = if format_str == "flac" {
                        hifi_core::codec::FlacEncoderWrapper::new(sample_rate, 24).ok()
                    } else {
                        None
                    };

                    let stop = loop_run_flag.clone();
                    let stream_error_clone = stream_error_clone.clone();
                    let format_str = format_str.clone();
                    let active_receiver_count_capture = active_receiver_count_capture.clone();
                    let rf_worst_jitter_capture = rf_worst_jitter_capture.clone();
                    let rf_nack_rate_capture = rf_nack_rate_capture.clone();
                    let seq_clone = seq_clone.clone();
                    let pool_rx = pool_rx.clone();
                    let tx_clone = tx_clone.clone();
                    let meter_cb = meter_tx.clone();
                    let cipher = cipher.clone();
                    let tpdf_table = tpdf_table.clone();
                    let mut dither_idx = dither_idx;

                    let mut input_chunk = Vec::<(f32, f32)>::with_capacity(4096);
                    let mut resampled = Vec::<(f32, f32)>::with_capacity(4096);
                    let mut frame_data = Vec::<f32>::with_capacity(8192);
                    let mut encoded = Vec::<u8>::with_capacity(7680);
                    let mut auto_tuner = AutoTuneController::new();
                    let mut prev_format_flag: u8 = 255;
                    let mut opus_head_us: u64 = 0;
                    let mut last_meter_us: u64 = 0;

                    device.build_input_stream(
                        cfg,
                        move |data: &[f32], _| {
                    if let Some(outcome) = rt.ensure() {
                        log::info!("RT-02: WASAPI capture callback thread promoted: {outcome:?}");
                    }
                    if !stop.load(Ordering::Relaxed) { return; }

                    let capture_us = hifi_core::dsp::get_time_us();
                    let tracer = hifi_core::trace::global();
                    let tracing = tracer.is_armed();

                    let n_rx = active_receiver_count_capture.load(Ordering::Relaxed);
                    let worst_jitter_ms = rf_worst_jitter_capture.load(Ordering::Relaxed);
                    let nack_rate_per_s = (rf_nack_rate_capture.load(Ordering::Relaxed) as f64) / 10.0;
                    let decision = auto_tuner.evaluate(
                        &format_str,
                        n_rx,
                        worst_jitter_ms,
                        nack_rate_per_s,
                        capture_us / 1000,
                    );
                    let format_flag = decision.format_flag;
                    if capture_us.saturating_sub(last_meter_us) >= 40_000 {
                        last_meter_us = capture_us;
                        let total_f = data.len() / channels.max(1);
                        let mut sum_l = 0.0f32;
                        let mut sum_r = 0.0f32;
                        let mut peak_l = 0.0f32;
                        let mut peak_r = 0.0f32;
                        let mut wave_l = [0.0f32; 64];
                        let mut wave_r = [0.0f32; 64];
                        if total_f > 0 {
                            for i in 0..total_f {
                                let l = data[i * channels];
                                let r = if channels > 1 { data[i * channels + 1] } else { l };
                                sum_l += l * l;
                                sum_r += r * r;
                                peak_l = peak_l.max(l.abs());
                                peak_r = peak_r.max(r.abs());
                            }
                            let inv_n = 1.0 / (total_f as f32);
                            for k in 0..64 {
                                let idx = (k * total_f) / 64;
                                wave_l[k] = data[idx * channels].clamp(-1.0, 1.0);
                                wave_r[k] = if channels > 1 {
                                    data[idx * channels + 1].clamp(-1.0, 1.0)
                                } else {
                                    wave_l[k]
                                };
                            }
                            let _ = meter_cb.try_send(NativeMeterFrame {
                                rms_l: (sum_l * inv_n).sqrt(),
                                rms_r: (sum_r * inv_n).sqrt(),
                                peak_l,
                                peak_r,
                                wave_l,
                                wave_r,
                                format_flag,
                                opus_chunk_frames: decision.opus_chunk_frames,
                                opus_bitrate: decision.opus_bitrate,
                                active_rx: n_rx,
                            });
                        }
                    }
                    if format_flag != prev_format_flag {
                        prev_format_flag = format_flag;
                        opus_accumulator.clear();
                        opus_head_us = 0;
                    }

                    if format_flag == 5 || format_flag == 6 {
                        if opus_accumulator.is_empty() {
                            opus_head_us = capture_us;
                        }
                        let frames_in = data.len() / channels.max(1);
                        input_chunk.clear();
                        for i in 0..frames_in {
                            let l = data[i * channels];
                            let r = if channels > 1 { data[i * channels + 1] } else { l };
                            input_chunk.push((l, r));
                        }

                        if format_flag == 5 {
                            // Opus strictly requires 48 kHz: copy directly when capture is
                            // already 48 kHz to eliminate chunked rubato alignment jitter.
                            if (sample_rate as f32 - 48_000.0).abs() < 0.5 {
                                for &(l, r) in &input_chunk {
                                    opus_accumulator.push(l);
                                    opus_accumulator.push(r);
                                }
                            } else {
                                resampled.clear();
                                asrc.process_chunk_into(&input_chunk, &mut resampled);
                                for &(l, r) in &resampled {
                                    opus_accumulator.push(l);
                                    opus_accumulator.push(r);
                                }
                            }
                        } else {
                            // FLAC passes native chunk perfectly
                            for &(l, r) in &input_chunk {
                                opus_accumulator.push(l);
                                opus_accumulator.push(r);
                            }
                        }

                        let chunk_size = if format_flag == 6 { 4096 } else { decision.opus_chunk_frames };
                        if let Some(ref mut enc) = opus_encoder {
                            if decision.opus_bitrate != last_opus_bitrate {
                                enc.set_bitrate(decision.opus_bitrate);
                                last_opus_bitrate = decision.opus_bitrate;
                            }
                        }
                        while opus_accumulator.len() >= chunk_size * 2 {
                            frame_data.clear();
                            frame_data.extend(opus_accumulator.drain(..chunk_size * 2));
                            // RT-06: `encoded` is the caller-owned buffer both
                            // encoders write into, so neither allocates a `Vec` per
                            // frame on the capture thread. FLAC's inner
                            // `encode_frames` still allocates once inside
                            // libflac_rs, which has no in-place entry point, but it
                            // runs on 4096-frame chunks — a dozen times a second
                            // against Opus's two hundred.
                            let encoded_ok = if format_flag == 6 {
                                matches!(
                                    flac_encoder
                                        .as_mut()
                                        .map(|enc| enc.encode_float_into(&frame_data, &mut encoded)),
                                    Some(Ok(()))
                                )
                            } else {
                                matches!(
                                    opus_encoder
                                        .as_mut()
                                        .map(|enc| enc.encode_float_into(&frame_data, 7680, &mut encoded)),
                                    Some(Ok(()))
                                )
                            };

                            // S1-1: taken before the packetisation branch below, so
                            // the `capture->encode` leg is the codec's own cost and
                            // nothing else. Gated because `get_time_us` is a syscall
                            // on some platforms and this runs 200 times a second on
                            // the capture thread.
                            let encode_done_us = if tracing {
                                hifi_core::dsp::get_time_us()
                            } else {
                                0
                            };

                            if encoded_ok {
                                if format_flag == 5 {
                                    // S0-2: the XOR parity blocks that used to be
                                    // appended here are gone. No receiver ever decoded
                                    // them — `extract_primary_payload` read the primary
                                    // and dropped the rest — so they were pure cost.
                                    // The 2-byte length prefix stays: it is not part of
                                    // the FEC scheme, it is how the Opus payload is
                                    // delimited, and every receiver reads it.
                                    //
                                    // S0-3: advertise LBRR only when the encoder was
                                    // actually configured to produce it, so the
                                    // receiver stops requesting FEC that does not
                                    // exist on the low-latency profile.
                                    let mut flags = format_flag;
                                    if opus_encoder.as_ref().is_some_and(|enc| enc.in_band_fec()) {
                                        flags |= hifi_core::packet::FLAG_INBAND_FEC;
                                    }

                                    let sr = if format_flag == 5 { 48000 } else { sample_rate as u32 };
                                    let sv = seq_clone.fetch_add(1, Ordering::Relaxed);
                                    let current_time_us = opus_head_us;
                                    let step_us = ((chunk_size as u64) * 1_000_000) / u64::from(sr.max(1));
                                    opus_head_us = opus_head_us.saturating_add(step_us);
                                    if tracing {
                                        tracer.begin(sv, current_time_us);
                                        tracer.stamp(sv, hifi_core::trace::Stage::Encode, encode_done_us);
                                    }

                                    let payload_bytes = 2 + encoded.len();
                                    let offset = if use_udp { 0 } else { 4 };
                                    let packet_size = hifi_core::packet::RTP_HEADER_SIZE
                                        + payload_bytes
                                        + if cipher.is_some() { 16 } else { 0 };

                                    let mut final_packet = pool_rx.try_recv().unwrap_or_default();
                                    final_packet.resize(offset + packet_size, 0);

                                    hifi_core::packet::write_rtp_header(
                                        &mut final_packet[offset..],
                                        flags,
                                        sr,
                                        sv,
                                        current_time_us,
                                        ssrc,
                                    );

                                    let payload_dest = &mut final_packet[offset + hifi_core::packet::RTP_HEADER_SIZE..offset + hifi_core::packet::RTP_HEADER_SIZE + payload_bytes];
                                    payload_dest[0..2].copy_from_slice(&(encoded.len() as u16).to_le_bytes());
                                    payload_dest[2..].copy_from_slice(&encoded);

                                    let mut final_size = hifi_core::packet::RTP_HEADER_SIZE + payload_bytes;
                                    if let Some((c, key_prefix)) = &cipher {
                                        if let Some(sealed) = hifi_core::packet::seal_payload_in_place(
                                            &mut final_packet[offset..],
                                            payload_bytes,
                                            c,
                                            key_prefix,
                                            sv,
                                        ) {
                                            final_size = sealed;
                                        }
                                    }
                                    final_packet.truncate(offset + final_size);

                                    if !use_udp {
                                        final_packet[0..4].copy_from_slice(&(final_size as u32).to_le_bytes());
                                    }

                                    let _ = tx_clone.try_send((sv, final_packet));
                                } else {
                                    // FLAC or other compressed formats over TCP
                                    let flags = format_flag;
                                    let sr = if format_flag == 5 { 48000 } else { sample_rate as u32 };
                                    let sv = seq_clone.fetch_add(1, Ordering::Relaxed);
                                    let current_time_us = opus_head_us;
                                    let step_us = ((chunk_size as u64) * 1_000_000) / u64::from(sr.max(1));
                                    opus_head_us = opus_head_us.saturating_add(step_us);
                                    if tracing {
                                        tracer.begin(sv, current_time_us);
                                        tracer.stamp(sv, hifi_core::trace::Stage::Encode, encode_done_us);
                                    }

                                    let payload_bytes = encoded.len();
                                    let offset = if use_udp { 0 } else { 4 };
                                    let packet_size = hifi_core::packet::RTP_HEADER_SIZE
                                        + payload_bytes
                                        + if cipher.is_some() { 16 } else { 0 };

                                    let mut final_packet = pool_rx.try_recv().unwrap_or_default();
                                    final_packet.resize(offset + packet_size, 0);

                                    hifi_core::packet::write_rtp_header(
                                        &mut final_packet[offset..],
                                        flags,
                                        sr,
                                        sv,
                                        current_time_us,
                                        ssrc,
                                    );

                                    final_packet[offset + hifi_core::packet::RTP_HEADER_SIZE..offset + hifi_core::packet::RTP_HEADER_SIZE + payload_bytes]
                                        .copy_from_slice(&encoded);

                                    let mut final_size = hifi_core::packet::RTP_HEADER_SIZE + payload_bytes;
                                    if let Some((c, key_prefix)) = &cipher {
                                        if let Some(sealed) = hifi_core::packet::seal_payload_in_place(
                                            &mut final_packet[offset..],
                                            payload_bytes,
                                            c,
                                            key_prefix,
                                            sv,
                                        ) {
                                            final_size = sealed;
                                        }
                                    }
                                    final_packet.truncate(offset + final_size);

                                    if !use_udp {
                                        final_packet[0..4].copy_from_slice(&(final_size as u32).to_le_bytes());
                                    }

                                    let _ = tx_clone.try_send((sv, final_packet));
                                }
                            }

                        }
                        return;
                    }

                    let total_frames = data.len() / channels.max(1);

                    // One table for the wire size of a stereo frame, shared with
                    // the packer and the decoder. See the note on `format_flag`
                    // above for what having a second, wrong copy of it cost.
                    let pcm_format = hifi_core::dsp::AudioFormat::from_tag(format_flag)
                        .unwrap_or(hifi_core::dsp::AudioFormat::Float32);
                    let frame_size = pcm_format.pcm_frame_size().unwrap_or(8);
                    let needs_dither = matches!(
                        pcm_format,
                        hifi_core::dsp::AudioFormat::Pcm16 | hifi_core::dsp::AudioFormat::Pcm24
                    );

                    // For TCP, we can use larger chunk sizes since we don't worry about MTU fragmentation
                    // 480 frames ≈ 10ms at 48kHz. Reduces packet rate over WiFi compared to 128 frames.
                    let mut chunk_size = 480;
                    if use_udp {
                        // Fit inside one Ethernet MTU (<= 1400 bytes). For 1-2 devices cap at
                        // 128 frames (~2.67 ms at 48 kHz); for 3+ wireless devices pack up to
                        // 240 frames (<= 5 ms, e.g. 960 B PCM16 / 1350 B PCM24) to cut AP TX bursts ~47%.
                        let max_udp_frames = if active_receiver_count_capture.load(Ordering::Relaxed) >= 3 {
                            240
                        } else {
                            128
                        };
                        chunk_size = (1352 / frame_size.max(1)).min(max_udp_frames);
                    }

                    for chunk_idx in 0..total_frames.div_ceil(chunk_size) {
                        let start_frame = chunk_idx * chunk_size;
                        let frames = (total_frames - start_frame).min(chunk_size);
                        let process_data = &data[start_frame * channels..(start_frame + frames) * channels];

                        let payload_bytes = frames * frame_size;

                        let flags = format_flag;
                        let sr = sample_rate;
                        let sv = seq_clone.fetch_add(1, Ordering::Relaxed);
                        let frame_offset_us = ((start_frame as u64) * 1_000_000) / u64::from(sample_rate.max(1));
                        let current_time_us = capture_us.saturating_add(frame_offset_us);
                        if tracing {
                            tracer.begin(sv, current_time_us);
                            // The PCM path has no encoder; `capture->encode` is the
                            // quantise-and-pack loop above, which is the honest analogue.
                            tracer.stamp(
                                sv,
                                hifi_core::trace::Stage::Encode,
                                hifi_core::dsp::get_time_us(),
                            );
                        }

                        let offset = if use_udp { 0 } else { 4 };
                        let packet_size = hifi_core::packet::RTP_HEADER_SIZE
                            + payload_bytes
                            + if cipher.is_some() { 16 } else { 0 };

                        let mut final_packet = pool_rx.try_recv().unwrap_or_default();
                        final_packet.resize(offset + packet_size, 0);

                        hifi_core::packet::write_rtp_header(
                            &mut final_packet[offset..],
                            flags,
                            sr,
                            sv,
                            current_time_us,
                            ssrc,
                        );

                        let primary_slice = &mut final_packet[offset + hifi_core::packet::RTP_HEADER_SIZE..offset + hifi_core::packet::RTP_HEADER_SIZE + payload_bytes];

                        // Convert and pack data.
                        // Fastpath: Stereo Float32 PCM is already native IEEE 754 f32 — zero-copy memcpy directly into final packet
                        if pcm_format == hifi_core::dsp::AudioFormat::Float32 && channels == 2 {
                            let byte_slice = unsafe {
                                std::slice::from_raw_parts(
                                    process_data.as_ptr().cast::<u8>(),
                                    std::mem::size_of_val(process_data),
                                )
                            };
                            primary_slice.copy_from_slice(byte_slice);
                        } else {
                            for i in 0..frames {
                                let l = process_data[i * channels];
                                let r = if channels > 1 { process_data[i * channels + 1] } else { l };

                                let (dither_l, dither_r) = if needs_dither {
                                    let dl = tpdf_table[dither_idx & 0xFFFF];
                                    let dr = tpdf_table[(dither_idx + 1) & 0xFFFF];
                                    dither_idx = dither_idx.wrapping_add(2);
                                    (dl, dr)
                                } else {
                                    (0.0, 0.0)
                                };

                                hifi_core::dsp::pack_pcm_frame(
                                    &mut primary_slice[i * frame_size..(i + 1) * frame_size],
                                    pcm_format,
                                    l,
                                    r,
                                    dither_l,
                                    dither_r,
                                );
                            }
                        }

                        let mut final_size = hifi_core::packet::RTP_HEADER_SIZE + payload_bytes;
                        if let Some((c, key_prefix)) = &cipher {
                            if let Some(sealed) = hifi_core::packet::seal_payload_in_place(
                                &mut final_packet[offset..],
                                payload_bytes,
                                c,
                                key_prefix,
                                sv,
                            ) {
                                final_size = sealed;
                            }
                        }
                        final_packet.truncate(offset + final_size);

                        // Prefix packet with its 4-byte length if TCP
                        if !use_udp {
                            final_packet[0..4].copy_from_slice(&(final_size as u32).to_le_bytes());
                        }

                        if tx_clone.try_send((sv, final_packet)).is_err() {
                            // Queue full, drop packet
                        }

                    } // end chunk loop
                        },
                        move |e| {
                            log::error!("OPT-4: WASAPI stream error: {} (device might have changed, triggering restart)", e);
                            stream_error_clone.store(true, Ordering::Relaxed);
                        },
                        None,
                    )
                };

                let stream = match build_capture_stream(&config) {
                    Ok(s) => Ok(s),
                    Err(e) if !matches!(config.buffer_size, cpal::BufferSize::Default) => {
                        log::warn!(
                            "OPT-4: WASAPI fixed buffer {:?} rejected ({e}); retrying with BufferSize::Default",
                            config.buffer_size
                        );
                        let mut fallback_config = config.clone();
                        fallback_config.buffer_size = cpal::BufferSize::Default;
                        build_capture_stream(&fallback_config)
                    }
                    Err(e) => Err(e),
                };

                match stream {
                    Ok(s) => {
                        // RT-02: the MMCSS "Pro Audio" registration used to happen
                        // here, on the supervisor thread, which is not the thread
                        // WASAPI calls back on — so it bought the sleeping thread a
                        // scheduling guarantee and the audio thread nothing. It now
                        // happens on first entry to the capture callback. (The block
                        // was also unguarded `windows_sys::`, inside a region compiled
                        // for every desktop OS, so this crate could not build for
                        // Linux or macOS at all.)
                        let _ = s.play();
                        log::info!(
                            "OPT-4: WASAPI loopback streaming to 127.0.0.1:41234 for PIN {}",
                            pin
                        );
                        // Block until stop is requested (flag set to false by stop_native_audio) OR stream errored
                        while stop_flag.load(Ordering::Relaxed)
                            && !stream_error_flag.load(Ordering::Relaxed)
                        {
                            std::thread::sleep(std::time::Duration::from_millis(100));
                        }

                        loop_run_flag.store(false, Ordering::Relaxed);

                        if !stop_flag.load(Ordering::Relaxed) {
                            log::info!("OPT-4: WASAPI loopback stopped");
                            break;
                        } else {
                            log::warn!(
                                "OPT-4: Stream died, attempting to reconnect to new default device in 1s..."
                            );
                            std::thread::sleep(std::time::Duration::from_secs(1));
                        }
                    }
                    Err(e) => {
                        log::error!(
                            "OPT-4: Failed to build WASAPI input stream: {}, retrying in 1s...",
                            e
                        );
                        loop_run_flag.store(false, Ordering::Relaxed);
                        debug_log(&format!("CPAL Build Error: {e}"));
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                }
            }
        });

        Ok(format!(
            "WASAPI bit-perfect loopback started for PIN {}",
            pin
        ))
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = pin;
        Ok("Native audio bypass not supported on mobile".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{PacketCache, build_receiver_tcp_candidates, debug_log_path};

    #[test]
    fn builds_candidate_ports_for_android_receiver() {
        let candidates = build_receiver_tcp_candidates("192.168.1.50", 41234);
        assert_eq!(candidates.first().unwrap(), "192.168.1.50:41234");
        assert!(candidates.contains(&"192.168.1.50:41235".to_string()));
        assert!(candidates.contains(&"192.168.1.50:42000".to_string()));
    }

    /// The connect site parses these. Every candidate built from an IP literal has
    /// to be a parseable socket address, or the probe loop fails on input that is
    /// perfectly valid — which is what `::1:41234` did.
    #[test]
    fn ipv6_candidates_are_bracketed_and_parseable() {
        for input in ["::1", "fe80::1", "[::1]:41300", "[fe80::abcd]:41234"] {
            let candidates = build_receiver_tcp_candidates(input, 41234);
            assert!(!candidates.is_empty(), "{input} produced no candidates");
            for candidate in &candidates {
                assert!(
                    candidate.parse::<std::net::SocketAddr>().is_ok(),
                    "{input} produced unparseable candidate {candidate}"
                );
            }
        }
    }

    /// `fe80::1` has colons but no port. Splitting on the last one reads `1` as the
    /// port and `fe80:` as the host, which is neither the address the user typed nor
    /// a valid one.
    #[test]
    fn bare_ipv6_literal_is_not_split_into_host_and_port() {
        let candidates = build_receiver_tcp_candidates("fe80::1", 41234);
        assert_eq!(candidates.first().unwrap(), "[fe80::1]:41234");
        assert!(
            !candidates
                .iter()
                .any(|c| c.contains("fe80:]") || c.ends_with(":1")),
            "the trailing `1` was read as a port: {:?}",
            &candidates[..candidates.len().min(4)]
        );
    }

    /// A hostname is not a socket address and must survive untouched for
    /// `to_socket_addrs` to resolve. It used to reach `parse().unwrap()`.
    #[test]
    fn hostnames_are_preserved_for_resolution() {
        let candidates = build_receiver_tcp_candidates("myphone.local", 41234);
        assert_eq!(candidates.first().unwrap(), "myphone.local:41234");
        assert!(candidates.contains(&"myphone.local:42000".to_string()));

        let with_port = build_receiver_tcp_candidates("myphone.local:41300", 41234);
        assert_eq!(with_port.first().unwrap(), "myphone.local:41300");
    }

    /// The diagnostic log has to land somewhere that exists on the machine running
    /// the code. The old literal happened to work on exactly one machine; what
    /// matters is that the path is now *derived from the environment*, so the
    /// assertion is that it sits under the directory the environment names — not
    /// that it avoids any particular username, since on this machine
    /// `%LOCALAPPDATA%` legitimately contains one.
    #[test]
    fn debug_log_path_is_machine_local_and_writable() {
        let path = debug_log_path();
        assert!(path.is_absolute(), "{} is not absolute", path.display());

        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("XDG_STATE_HOME"))
            .or_else(|| std::env::var_os("HOME"))
            .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
        assert!(
            path.starts_with(&base) || path.starts_with(std::env::temp_dir()),
            "{} is under neither {} nor the temp directory, so it is not \
             environment-derived",
            path.display(),
            base.display()
        );

        let parent = path
            .parent()
            .expect("log path must have a parent directory");
        assert!(
            parent.is_dir(),
            "{} was not created, so every write silently fails",
            parent.display()
        );
        // Resolved once: a second call must not pick a different file.
        assert_eq!(path, debug_log_path());
    }

    /// The regression guard for the original defect. Nine sites named one
    /// developer's home directory; a tenth would be just as invisible, because
    /// every write of this kind discards its error.
    #[test]
    fn no_hard_coded_home_directory_remains() {
        let src = include_str!("lib.rs");
        // Only the shipped code. This module quotes the offending paths on purpose,
        // both in the needles below and in the doc comment on `debug_log_path`, and
        // a guard that matches itself proves nothing.
        let production = src
            .split_once("\n#[cfg(test)]")
            .map_or(src, |(before, _)| before);

        for (n, line) in production.lines().enumerate() {
            if line.trim_start().starts_with("///") {
                continue;
            }
            assert!(
                !line.contains("C:\\\\Users\\\\") && !line.contains("/Users/Vedan"),
                "line {} hard-codes a home directory: {}",
                n + 1,
                line.trim()
            );
        }
    }

    /// The retransmit cache stores what was sent, and the NACK responder matches
    /// on the low 16 bits of the sequence, so a slot must hold the payload for the
    /// sequence it claims — the whole payload, and nothing left over from the
    /// packet that occupied the slot 2048 packets ago.
    #[test]
    fn packet_cache_overwrites_a_slot_completely() {
        let mut cache = PacketCache::new();
        cache.insert(5, &[0xAAu8; 300]);
        // 2048 later lands in the same slot with a shorter payload.
        cache.insert(5 + 2048, &[0xBBu8; 40]);

        let (seq, payload) = cache.buffer[5].clone().expect("slot 5 occupied");
        assert_eq!(seq, 5 + 2048);
        assert_eq!(payload, vec![0xBBu8; 40], "stale tail from the old payload");
    }

    #[test]
    fn packet_cache_reuses_slot_allocations() {
        let mut cache = PacketCache::new();
        for seq in 0..2048u64 {
            cache.insert(seq, &[1u8; 456]);
        }
        let caps: Vec<usize> = cache
            .buffer
            .iter()
            .map(|s| s.as_ref().unwrap().1.capacity())
            .collect();
        for round in 1..4u64 {
            for seq in 0..2048u64 {
                cache.insert(round * 2048 + seq, &[2u8; 456]);
            }
        }
        for (idx, cap) in caps.iter().enumerate() {
            assert_eq!(
                cache.buffer[idx].as_ref().unwrap().1.capacity(),
                *cap,
                "slot {idx} reallocated"
            );
        }
    }

    #[test]
    fn auto_tuner_preserves_small_group_lossless_and_scales_frames_without_crushing_bitrate() {
        let mut tuner = super::AutoTuneController::new();
        // Solo & small group (1..=4) on clean Wi-Fi keeps int24 lossless (4u8) & 5 ms frames.
        for n in [1usize, 2, 4] {
            let d = tuner.evaluate("auto", n, 16, 0.0, 1_000);
            assert_eq!(
                d.format_flag, 4,
                "clean {n}-device group must stay int24 lossless"
            );
            assert_eq!(d.opus_chunk_frames, 240);
            assert_eq!(d.opus_bitrate, 320_000);
        }

        // 6 receivers steps seamlessly to 10 ms (480 frames) Fullband Opus at 320 kbps (-50% TX pps).
        let med = tuner.evaluate("auto", 6, 18, 0.2, 2_000);
        assert_eq!(med.format_flag, 5);
        assert_eq!(med.opus_chunk_frames, 480);
        assert_eq!(med.opus_bitrate, 320_000);

        // 10 receivers scales frame aggregation to 20 ms (960 frames) while preserving 320 kbps Fullband.
        let large = tuner.evaluate("auto", 10, 22, 0.5, 3_000);
        assert_eq!(large.format_flag, 5);
        assert_eq!(large.opus_chunk_frames, 960);
        assert_eq!(large.opus_bitrate, 320_000);

        // Returning to 2 clean devices steps frame size down after >=3s and recovers to int24 after >=10s.
        let still_held = tuner.evaluate("auto", 2, 14, 0.0, 4_000);
        assert_eq!(still_held.opus_chunk_frames, 960);
        let recovered_frames = tuner.evaluate("auto", 2, 14, 0.0, 8_000);
        assert_eq!(recovered_frames.opus_chunk_frames, 240);
        let recovered_lossless = tuner.evaluate("auto", 2, 14, 0.0, 15_000);
        assert_eq!(recovered_lossless.format_flag, 4);
    }

    #[test]
    fn auto_tuner_adapts_on_sustained_rf_jitter_for_small_groups_and_recovers() {
        let mut tuner = super::AutoTuneController::new();
        // Transient 1-second spike does not prematurely degrade a 3-device group.
        let transient = tuner.evaluate("auto", 3, 45, 3.0, 1_000);
        assert_eq!(transient.format_flag, 4);

        // Sustained RF jitter >= 2 s drops safely to 10 ms 320 kbps Opus.
        let _ = tuner.evaluate("auto", 3, 45, 3.0, 2_000);
        let adapted = tuner.evaluate("auto", 3, 45, 3.0, 4_100);
        assert_eq!(adapted.format_flag, 5);
        assert_eq!(adapted.opus_chunk_frames, 480);
        assert_eq!(adapted.opus_bitrate, 320_000);
    }
}

#[tauri::command]
async fn stop_native_audio(app: tauri::AppHandle) -> Result<String, String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let guard = WASAPI_RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(flag) = guard.as_ref() {
            flag.store(false, Ordering::Relaxed);
            log::info!("OPT-4: Stop signal sent to WASAPI loopback thread");
        }
    }
    if let Ok(mut sg) = NATIVE_AUDIO_SESSION.lock() {
        *sg = None;
    }
    let _ = app.emit("native-audio-state", NativeAudioSession::default());
    Ok("Native audio bypass stopped".to_string())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
static RECEIVER_RUNNING: std::sync::OnceLock<Arc<AtomicBool>> = std::sync::OnceLock::new();

#[cfg(not(any(target_os = "android", target_os = "ios")))]
static RECEIVER_VOLUME: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(1065353216); // 1.0f32

#[tauri::command]
async fn start_native_receiver(pin: String, key_hex: Option<String>) -> Result<String, String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        use std::net::UdpSocket;
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };

        if let Some(flag) = RECEIVER_RUNNING.get() {
            if flag.load(Ordering::Relaxed) {
                return Ok("Native receiver already running".to_string());
            }
        }

        let stop_flag = Arc::new(AtomicBool::new(true));
        let _ = RECEIVER_RUNNING.set(stop_flag.clone());
        stop_flag.store(true, Ordering::Relaxed);

        let ring = Arc::new(dsp::AudioRingBuffer::new(200));
        let dsp_mutex = Arc::new(std::sync::Mutex::new(dsp::DspEngine::new(48000.0)));
        let pending_params = Arc::new(dsp::PendingDspParams::new());

        let udp = match UdpSocket::bind("0.0.0.0:0") {
            Ok(s) => {
                match s.try_clone() {
                    Ok(dup) => {
                        let socket2_sock = socket2::Socket::from(dup);
                        let _ = socket2_sock.set_tos(0xB8);
                    }
                    // DSCP is an optimisation; losing it is not worth aborting the
                    // process over, which is what the `.unwrap()` here did.
                    Err(e) => log::warn!("Could not set DSCP on the UDP socket: {e}"),
                }
                s
            }
            Err(e) => return Err(format!("UDP bind failed: {}", e)),
        };

        if let Err(e) = udp.send_to(
            b"HIFI_PING",
            (
                std::net::Ipv4Addr::LOCALHOST,
                hifi_core::ports::DEFAULT_AUDIO,
            ),
        ) {
            log::warn!("OPT-4 Receiver: Failed to ping server: {}", e);
        }

        let udp_recv = udp
            .try_clone()
            .map_err(|e| format!("UDP socket clone failed: {e}"))?;
        let stop_clone = stop_flag.clone();
        let ring_clone = ring.clone();

        std::thread::spawn(move || {
            let key_bytes = if let Some(hex) = key_hex.as_ref() {
                let mut b = [0u8; 32];
                if hex.len() == 64 {
                    for i in 0..32 {
                        if let Ok(v) = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16) {
                            b[i] = v;
                        }
                    }
                }
                Some(b)
            } else {
                None
            };
            // BLOCK-08: this thread used to parse a framing that no producer in
            // this repository has ever emitted — a 16-byte header with the flags
            // in byte 0, and AEAD over bytes 8.. with only bytes 0..8 as
            // associated data. Every real sender here (this app's own broadcast
            // path, the server's capture path) writes
            // `hifi_core::packet::build_rtp_packet`: a 32-byte header, the whole
            // header as AAD, ciphertext from byte 32. Receiver mode could not
            // decode a single packet from any of them. It now runs the same
            // parse the Android receiver runs, which also gets it FEC handling,
            // Opus/FLAC decoding and network-delay accounting for free.
            // CRYPTO-02: the receive side holds the room key and derives each
            // sender's session key from the SSRC in its packets, caching the last.
            let cipher = key_bytes.map(hifi_core::packet::RoomCipher::new);

            let mut opus_decoder = hifi_core::codec::OpusDecoderWrapper::new(48_000).ok();
            let mut flac_decoder = hifi_core::codec::FlacDecoderWrapper::new();
            let mut dedup = hifi_core::packet::DuplicateFilter::new();
            let mut last_seq: Option<u64> = None;

            let mut buf = [0u8; 8192];
            let _ = udp_recv.set_read_timeout(Some(std::time::Duration::from_millis(200)));

            while stop_clone.load(Ordering::Relaxed) {
                if let Ok((size, _)) = udp_recv.recv_from(&mut buf) {
                    // S1-1: the arrival instant, taken before the sequence is even
                    // known, so `transmit->receive` is the wire and nothing else.
                    // Unconditional because this is not a real-time thread and the
                    // clock read is cheaper than the branch is worth here.
                    let recv_us = hifi_core::dsp::get_time_us();
                    let Some(seq) = hifi_core::packet::sequence_from_header(&buf[..size]) else {
                        continue;
                    };

                    let Some(packet_size) =
                        hifi_core::packet::decrypt_packet_if_needed(&mut buf[..size], &cipher, seq)
                    else {
                        continue;
                    };

                    // Dedup *after* the tag verifies. The sequence number is AAD,
                    // so an unauthenticated one is attacker controlled: a single
                    // forged datagram claiming a far-future sequence would advance
                    // the window's high-water mark and every genuine packet behind
                    // it would then be discarded as a replay.
                    if dedup.is_duplicate(seq) {
                        continue;
                    }

                    hifi_core::packet::parse_audio_packet(
                        &buf[..packet_size],
                        &ring_clone,
                        opus_decoder.as_mut(),
                        Some(&mut flac_decoder),
                        seq,
                        &mut last_seq,
                        recv_us,
                    );
                }
            }
        });

        let stop_clone2 = stop_flag.clone();
        let ring_clone2 = ring.clone();
        let dsp_clone = dsp_mutex.clone();
        let params_clone = pending_params.clone();

        std::thread::spawn(move || {
            #[cfg(target_os = "windows")]
            let host =
                cpal::host_from_id(cpal::HostId::Wasapi).unwrap_or_else(|_| cpal::default_host());
            #[cfg(not(target_os = "windows"))]
            let host = cpal::default_host();

            let device = match host.default_output_device() {
                Some(d) => d,
                None => {
                    log::error!("No default output device for Native Receiver");
                    return;
                }
            };

            let config = match device.default_output_config() {
                Ok(c) => c,
                Err(e) => {
                    log::error!("No default output config for Native Receiver: {e}");
                    return;
                }
            };
            let mut conf: cpal::StreamConfig = config.into();
            conf.buffer_size = cpal::BufferSize::Default;

            // RT-02: three per-OS priority blocks used to sit here, on the thread
            // that builds the output stream and then parks. The render callback below
            // runs on cpal's own thread and is the code with the deadline, so the
            // promotion moved in there.

            log::info!(
                "OPT-4 Receiver: Started Native Audio output on {:?}",
                device
                    .description()
                    .map_or_default(|d| d.name().to_string())
            );

            let mut current_chunk: Option<(Vec<f64>, usize)> = None;
            let mut plc = hifi_core::plc::BurgConcealer::new();
            let mut rt =
                hifi_core::rt_priority::RtPromoter::new(hifi_core::rt_priority::ThreadRole::Audio);
            let stream = match device.build_output_stream(
                &conf,
                move |data: &mut [f32], _| {
                    if let Some(outcome) = rt.ensure() {
                        log::info!("RT-02: receiver render callback thread promoted: {outcome:?}");
                    }
                    if let Ok(mut dsp_engine) = dsp_clone.try_lock() {
                        let new_vol = f32::from_bits(
                            RECEIVER_VOLUME.load(std::sync::atomic::Ordering::Relaxed),
                        );
                        dsp_engine.set_target_volume(new_vol);

                        let update = params_clone.take_pending_update();
                        dsp_engine.set_eq_enabled(update.eq_enabled);
                        if let Some(gains) = &update.gains {
                            dsp_engine.set_eq_gains(gains);
                        }
                        dsp_engine.set_spatializer_enabled(update.spatializer_enabled);
                        dsp_engine.set_normalizer_enabled(update.normalizer_enabled);

                        let channels = conf.channels as usize;
                        let frames = data.len() / channels;

                        for i in 0..frames {
                            let (l_f64, r_f64) =
                                ring_clone2.pop_stereo(&mut current_chunk, &mut plc);
                            let (proc_l, proc_r) =
                                dsp_engine.process_32bit(l_f64 as f32, r_f64 as f32);

                            data[i * channels] = proc_l;
                            if channels > 1 {
                                data[i * channels + 1] = proc_r;
                            }
                        }
                    } else {
                        let channels = conf.channels as usize;
                        let frames = data.len() / channels;
                        for i in 0..frames {
                            let (l, r) = ring_clone2.pop_stereo(&mut current_chunk, &mut plc);
                            data[i * channels] = l as f32;
                            if channels > 1 {
                                data[i * channels + 1] = r as f32;
                            }
                        }
                    }
                },
                |e| {
                    log::error!("Stream error: {}", e);
                },
                None,
            ) {
                Ok(s) => s,
                Err(e) => {
                    log::error!("Native Receiver output stream could not be built: {e}");
                    return;
                }
            };

            let _ = stream.play();
            while stop_clone2.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });

        Ok(format!("Native Receiver started for PIN {}", pin))
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        Ok("Not supported".to_string())
    }
}
#[tauri::command]
async fn stop_native_receiver() -> Result<String, String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if let Some(flag) = RECEIVER_RUNNING.get() {
            flag.store(false, Ordering::Relaxed);
            log::info!("OPT-4 Receiver: Stop signal sent");
        }
    }
    Ok("Native receiver stopped".to_string())
}

#[tauri::command]
async fn set_native_receiver_volume(volume: f32) -> Result<(), String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        RECEIVER_VOLUME.store(volume.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

/// S1-1: the accumulated latency report and the cursor into the trace ring.
///
/// Same shape and same reasoning as the receiver's: process-global because
/// `trace::global()` is, and the `Mutex` is only ever taken by a command handler —
/// never by the capture callback or the network thread that do the stamping.
static LATENCY_REPORT: std::sync::LazyLock<std::sync::Mutex<(hifi_core::trace::Aggregator, u64)>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new((hifi_core::trace::Aggregator::new(), 0)));

/// Arm or disarm the latency trace, clearing the report on either edge.
///
/// A shipping build leaves this off: while disarmed each stamp site costs one relaxed
/// atomic load and skips its clock read entirely, which is why the instrumentation can
/// stay in the hot paths rather than living behind a feature flag that nobody builds.
#[tauri::command]
async fn set_latency_trace_enabled(enabled: bool) -> Result<(), String> {
    if let Ok(mut guard) = LATENCY_REPORT.lock() {
        guard.0.reset();
        guard.1 = 0;
    }
    hifi_core::trace::global().arm(enabled);
    log::info!(
        "[Trace] latency trace {}",
        if enabled { "armed" } else { "disarmed" }
    );
    Ok(())
}

/// Fold every settled record since the last call into the report and return it.
///
/// `as_json` picks the machine-readable form; the default is the fixed-width table,
/// because the first consumer of this is a human reading a log while changing one
/// thing at a time.
#[tauri::command]
async fn latency_report(as_json: bool) -> Result<String, String> {
    let mut guard = LATENCY_REPORT
        .lock()
        .map_err(|_| "latency report lock poisoned".to_string())?;
    let (aggregator, cursor) = &mut *guard;
    aggregator.drain(hifi_core::trace::global(), cursor);
    Ok(if as_json {
        aggregator.to_json()
    } else {
        aggregator.to_table()
    })
}

/// Write the raw per-packet stamps to a CSV that `latency-probe report --stamps` reads.
///
/// This is the half of the measurement that the aggregated report cannot give: the
/// sender's `capture..transmit` stamps and the receiver's `capture..render` stamps live
/// in two processes on two hosts, and joining them means dumping both and replaying
/// them through one ring offline. Reads the ring from the beginning rather than from the
/// report cursor — the two consumers are independent, and a dump that silently depended
/// on whether a report had been polled first would be worse than useless.
#[tauri::command]
async fn dump_latency_stamps(path: String) -> Result<String, String> {
    let traces = hifi_core::trace::global().snapshot();
    if traces.is_empty() {
        return Err("no trace records; arm the trace and stream something first".into());
    }
    let csv = hifi_core::trace::stamps_csv(&traces);
    std::fs::write(&path, &csv).map_err(|e| format!("{path}: {e}"))?;
    Ok(format!("{} packets written to {path}", traces.len()))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn setup_desktop_features(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};

    let ctrl_alt_m = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyM);
    let ctrl_alt_p = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyP);
    let f13 = Shortcut::new(None, Code::F13);

    let _ = app.global_shortcut().register(ctrl_alt_m);
    let _ = app.global_shortcut().register(ctrl_alt_p);
    let _ = app.global_shortcut().register(f13);

    let show_receiver = MenuItemBuilder::new("Open Receiver Studio")
        .id("show_receiver")
        .build(app)?;
    let show_broadcaster = MenuItemBuilder::new("Open Broadcaster Monitor")
        .id("show_broadcaster")
        .build(app)?;
    let toggle_mute = MenuItemBuilder::new("Toggle Mute (Ctrl+Alt+M)")
        .id("toggle_mute")
        .build(app)?;
    let cycle_preset = MenuItemBuilder::new("Cycle DSP Preset (Ctrl+Alt+P)")
        .id("cycle_preset")
        .build(app)?;
    let quit = MenuItemBuilder::new("Exit Studio").id("quit").build(app)?;

    let menu = MenuBuilder::new(app)
        .item(&show_receiver)
        .item(&show_broadcaster)
        .separator()
        .item(&toggle_mute)
        .item(&cycle_preset)
        .separator()
        .item(&quit)
        .build()?;

    let _tray = TrayIconBuilder::new()
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show_receiver" => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            "show_broadcaster" => {
                if let Some(window) = app.get_webview_window("broadcaster") {
                    let _ = window.show();
                    let _ = window.set_focus();
                } else {
                    let _ = WebviewWindowBuilder::new(
                        app,
                        "broadcaster",
                        WebviewUrl::App("broadcaster.html".into()),
                    )
                    .title("Hi-Fi Broadcaster Monitor v8.0.0")
                    .inner_size(1400.0, 900.0)
                    .build();
                }
            }
            "toggle_mute" => {
                let _ = app.emit(
                    "global-hotkey",
                    HotkeyPayload {
                        action: "toggle_mute".to_string(),
                    },
                );
            }
            "cycle_preset" => {
                let _ = app.emit(
                    "global-hotkey",
                    HotkeyPayload {
                        action: "cycle_preset".to_string(),
                    },
                );
            }
            "quit" => {
                std::process::exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button,
                button_state,
                ..
            } = event
            {
                if button == MouseButton::Left && button_state == MouseButtonState::Up {
                    if let Some(window) = tray.app_handle().get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
            }
        })
        .build(app)?;

    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("info"));
    log::info!("Starting Hi-Fi Lossless Studio Desktop App v8.0.0");

    let builder = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            toggle_hud_mode,
            start_native_audio,
            stop_native_audio,
            get_native_audio_state,
            start_native_receiver,
            stop_native_receiver,
            set_native_receiver_volume,
            set_latency_trace_enabled,
            latency_report,
            dump_latency_stamps
        ])
        .plugin(tauri_plugin_shell::init());

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = {
        use tauri_plugin_global_shortcut::{Code, Modifiers, ShortcutState};
        builder.plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        let action = if shortcut
                            .matches(Modifiers::CONTROL | Modifiers::ALT, Code::KeyM)
                        {
                            "toggle_mute"
                        } else if shortcut.matches(Modifiers::CONTROL | Modifiers::ALT, Code::KeyP)
                        {
                            "cycle_preset"
                        } else if shortcut.matches(Modifiers::empty(), Code::F13) {
                            "f13_trigger"
                        } else {
                            ""
                        };

                        if !action.is_empty() {
                            let _ = app.emit(
                                "global-hotkey",
                                HotkeyPayload {
                                    action: action.to_string(),
                                },
                            );
                        }
                    }
                })
                .build(),
        )
    };

    builder
        .setup(|app| {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                setup_desktop_features(app)?;
            }
            #[cfg(any(target_os = "android", target_os = "ios"))]
            let _ = app;

            let autostart = std::env::args().any(|a| a == "--autostart" || a == "-a");
            let cli_pin = std::env::args()
                .position(|a| a == "--pin")
                .and_then(|i| std::env::args().nth(i + 1))
                .unwrap_or_else(|| "52460288".to_string());
            let cli_format = std::env::args()
                .position(|a| a == "--format")
                .and_then(|i| std::env::args().nth(i + 1))
                .unwrap_or_else(|| "auto".to_string());
            let cli_transport = std::env::args()
                .position(|a| a == "--transport")
                .and_then(|i| std::env::args().nth(i + 1))
                .unwrap_or_else(|| "udp".to_string());

            if autostart {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    log::info!("Auto-starting native audio broadcast for PIN {cli_pin} ({cli_format}/{cli_transport})...");
                    let _ = start_native_audio(
                        handle,
                        cli_pin,
                        cli_format,
                        cli_transport,
                        None,
                        Some("system".to_string()),
                        None,
                    )
                    .await;
                });
            }

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
