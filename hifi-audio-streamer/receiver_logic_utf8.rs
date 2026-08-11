
> fn parse_audio_packet(packet: &[u8], ring: &AudioRingBuffer, opus_decoder: 
Option<&hifi_core::codec::OpusDecoderWrapper>) {
      ring.packets_recv.fetch_add(1, Ordering::Relaxed);
  
      if packet.len() < 16 {
          return;
      }
      let flags = packet[0];
      let has_fec1 = flags & 0x80 != 0; // prev packet XOR parity appended
      let has_fec2 = flags & 0x40 != 0; // prev-prev packet XOR parity appended
      
      let format = hifi_core::dsp::AudioFormat::from_tag(flags);
      ring.stream_bit_depth.store(format as u8, Ordering::Relaxed);
      
      // Read 24-bit sample rate code (little-endian)
      let sample_rate = (packet[1] as u32) | ((packet[2] as u32) << 8) | ((packet[3] as u32) << 16);
      if sample_rate > 0 {
          ring.stream_sample_rate.store(sample_rate, Ordering::Relaxed);
      }
      
      let payload_start = 16usize;
      if packet.len() <= payload_start { return; }
      let full_payload = &packet[payload_start..];
  
      let primary = if format as u8 == 5 && full_payload.len() >= 2 {
          let len = u16::from_le_bytes([full_payload[0], full_payload[1]]) as usize;
          if full_payload.len() >= 2 + len {
              &full_payload[2..2+len]
          } else {
              full_payload
          }
      } else {
          full_payload
      };
      
      hifi_core::dsp::decode_and_push(primary, format, ring, opus_decoder);
  }
  
  fn read_full(stream: &mut TcpStream, buf: &mut [u8], is_running: &AtomicBool) -> std::io::Result<()> {
      let mut total = 0;
      while total < buf.len() && is_running.load(Ordering::Relaxed) {
          match stream.read(&mut buf[total..]) {
              Ok(0) => return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "EOF")),
              Ok(n) => total += n,
              Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                  // Yield to prevent CPU spinning on timeout
                  std::thread::sleep(Duration::from_millis(5));
              }
              Err(e) => return Err(e),
          }
      }
      if !is_running.load(Ordering::Relaxed) {
          return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "Stopped"));
      }
      Ok(())
  }
  
  #[no_mangle]
  pub extern "system" fn Java_com_example_hifireceive_AudioEngine_startEngineNative(
      mut env: JNIEnv,
      _class: JClass,
      ip: JString,
  ) -> jlong {
      let target_ip: String = env.get_string(&ip).map(|s| s.into()).unwrap_or_default();
      
      android_logger::init_once(
          android_logger::Config::default().with_tag("HIFI_RUST").with_max_level(log::LevelFilter::Info),
      );
      log::info!("Starting HiFi Streamer Engine for IP: {}", target_ip);
  
      let ring = Arc::new(AudioRingBuffer::new(16384));
      let is_running = Arc::new(AtomicBool::new(true));
      let conn_state = Arc::new(AtomicUsize::new(1));
      let visualizer_data = Arc::new(AtomicU32::new(0));
      // C6 FIX: Create shared lock-free parameter channel
      let pending_params = Arc::new(PendingDspParams::new());
      let e2ee_key: Arc<RwLock<Option<[u8; 32]>>> = Arc::new(RwLock::new(None));
  
      let ring_clone = ring.clone();
      let is_running_clone = is_running.clone();
      let conn_state_clone = conn_state.clone();
      let target_ip_clone = target_ip.clone();
      let e2ee_key_clone = e2ee_key.clone();
      
      let opus_decoder = Arc::new(hifi_core::codec::OpusDecoderWrapper::new(48000).unwrap());
      let opus_decoder_clone = opus_decoder.clone();
      
      // C1 FIX: Capture the JoinHandle so stopEngine can join the thread before freeing memory.
      let ring_udp = ring.clone();
      let is_running_udp = is_running.clone();
      let e2ee_key_udp = e2ee_key.clone();
      let opus_decoder_udp = opus_decoder.clone();
      
      let udp_thread = thread::spawn(move || {
          #[cfg(target_os = "android")]
          unsafe {
              let param = libc::sched_param { sched_priority: 1 };
              libc::sched_setscheduler(0, libc::SCHED_FIFO, &param);
              log::info!("OPT-7: UDP thread elevated to SCHED_FIFO priority 1");
          }
          
          let udp_socket = loop {
              match std::net::UdpSocket::bind("0.0.0.0:41234") {
                  Ok(s) => break s,
                  Err(e) => {
                      log::error!("Failed to bind UDP socket: {}", e);
                      std::thread::sleep(Duration::from_secs(1));
                      if !is_running_udp.load(Ordering::Relaxed) { return; }
                  }
              }
          };
          let _ = udp_socket.set_read_timeout(Some(Duration::from_millis(100)));
          log::info!("UDP Receiver listening on 0.0.0.0:41234");
          
          let mut buf = [0u8; 65536];
          let mut reorder_buffer = std::collections::BTreeMap::<u32, Vec<u8>>::new();
          let mut expected_seq: Option<u32> = None;
          
          while is_running_udp.load(Ordering::Relaxed) {
              if let Ok((size, _)) = udp_socket.recv_from(&mut buf) {
                  if size < 16 { continue; }
                  let mut payload = buf[..size].to_vec();
                  
                  let mut is_decrypted = false;
                  let mut decrypt_failed = false;
                  let mut size = payload.len();
                  
                  if size >= 24 {
                      if let Ok(guard) = e2ee_key_udp.read() {
                          if let Some(key_bytes) = &*guard {
                              let cipher = ChaCha20Poly1305::new(Key::from_slice(key_bytes));
                              let sv = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                              let mut nbuf = [0u8; 12];
                              let sv_u64 = sv as u64;
                              nbuf[0..8].copy_from_slice(&sv_u64.to_le_bytes());
                              let nonce = Nonce::from(nbuf);
                              
                              let aad = &payload[0..8];
                              let ct = &payload[8..size];
                              
                              match cipher.decrypt(&nonce, Payload { msg: ct, aad }) {
                                  Ok(pt) => {
                                      payload[8..8+pt.len()].copy_from_slice(&pt);
                                      size = 8 + pt.len();
                                      is_decrypted = true;
                                  }
                                  Err(_) => {
                                      decrypt_failed = true;
                                  }
                              }
                          }
                      }
                  }
                  
                  if decrypt_failed { continue; }
                  payload.truncate(size);
                  
                  let seq = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                  
                  if let Some(expected) = expected_seq {
                      if seq < expected && expected.saturating_sub(seq) < 1000 {
                          continue; // late packet
                      }
                  } else {
                      expected_seq = Some(seq);
                  }
                  
                  reorder_buffer.insert(seq, payload);
                  
                  let mut current_expected = expected_seq.unwrap();
                  if reorder_buffer.len() > 16 {
                      if let Some(&first_seq) = reorder_buffer.keys().next() {
                          current_expected = first_seq;
                      }
                  }
                  
                  let next_seq = current_expected.wrapping_add(1);
                  if !reorder_buffer.contains_key(&current_expected) {
                      if let Some(next_packet) = reorder_buffer.get(&next_seq) {
                          let flags = next_packet[0];
                          if flags & 0x80 != 0 {
                              if let Some(recovered) = recover_packet_from_fec(next_packet, current_expected) {
                                  parse_audio_packet(&recovered, &ring_udp, Some(&*opus_decoder_udp));
                                  current_expected = next_seq;
                              }
                          }
                      }
                  }
                  
                  while let Some(packet) = reorder_buffer.remove(&current_expected) {
                      parse_audio_packet(&packet, &ring_udp, Some(&*opus_decoder_udp));
                      current_expected = current_expected.wrapping_add(1);
                  }
                  
                  expected_seq = Some(current_expected);
              }
          }
          log::info!("UDP receiver thread stopped cleanly.");
      });
      
      let tcp_thread = thread::spawn(move || {
          // OPT-7: Elevate TCP receive thread to SCHED_FIFO priority 1.



> fn recover_packet_from_fec(packet: &[u8], target_seq: u32) -> Option<Vec<u8>> {
      let flags = packet[0];
      let has_fec1 = flags & 0x80 != 0;
      let has_fec2 = flags & 0x40 != 0;
      
      let payload_start = 16usize;
      if packet.len() <= payload_start + 2 { return None; }
      
      let full_payload = &packet[payload_start..];
      let primary_len = u16::from_le_bytes([full_payload[0], full_payload[1]]) as usize;
      let mut current_offset = 2 + primary_len;
      
      if full_payload.len() < current_offset { return None; }
      
      let mut fec_len = 0;
      let mut fec_data: Option<&[u8]> = None;
      
      let current_seq = u32::from_le_bytes([packet[4], packet[5], packet[6], packet[7]]);
      let diff = current_seq.wrapping_sub(target_seq);
      
      if diff == 1 && has_fec1 {
          if full_payload.len() < current_offset + 2 { return None; }
          fec_len = u16::from_le_bytes([full_payload[current_offset], full_payload[current_offset+1]]) as usize;
          current_offset += 2;
          if full_payload.len() < current_offset + fec_len { return None; }
          fec_data = Some(&full_payload[current_offset..current_offset + fec_len]);
      } else if diff == 2 && has_fec2 {
          if has_fec1 {
              if full_payload.len() < current_offset + 2 { return None; }
              let len1 = u16::from_le_bytes([full_payload[current_offset], full_payload[current_offset+1]]) as usize;
              current_offset += 2 + len1;
          }
          if full_payload.len() < current_offset + 2 { return None; }
          fec_len = u16::from_le_bytes([full_payload[current_offset], full_payload[current_offset+1]]) as usize;
          current_offset += 2;
          if full_payload.len() < current_offset + fec_len { return None; }
          fec_data = Some(&full_payload[current_offset..current_offset + fec_len]);
      }
      
      let fec_data = fec_data?;
      let primary = &full_payload[2..2+primary_len];
      
      let mut recovered = packet.to_vec();
      recovered[0] = flags & !0xC0; // clear FEC flags
      
      recovered[4] = (target_seq & 0xFF) as u8;
      recovered[5] = ((target_seq >> 8) & 0xFF) as u8;
      recovered[6] = ((target_seq >> 16) & 0xFF) as u8;
      recovered[7] = ((target_seq >> 24) & 0xFF) as u8;
      
      recovered.truncate(payload_start);
      recovered.extend_from_slice(&(fec_len as u16).to_le_bytes());
      
      let min_len = primary_len.min(fec_len);
      for i in 0..fec_len {
          let mut byte = fec_data[i];
          if i < min_len { byte ^= primary[i]; }
          recovered.push(byte);
      }
      
      Some(recovered)
  }
  
  fn parse_audio_packet(packet: &[u8], ring: &AudioRingBuffer, opus_decoder: 
Option<&hifi_core::codec::OpusDecoderWrapper>) {
      ring.packets_recv.fetch_add(1, Ordering::Relaxed);
  
      if packet.len() < 16 {
          return;
      }
      let flags = packet[0];
      let has_fec1 = flags & 0x80 != 0; // prev packet XOR parity appended



> fn parse_audio_packet(packet: &[u8], ring: &AudioRingBuffer, opus_decoder: 
Option<&hifi_core::codec::OpusDecoderWrapper>) {
      ring.packets_recv.fetch_add(1, Ordering::Relaxed);
  
      if packet.len() < 16 {
          return;
      }
      let flags = packet[0];
      let has_fec1 = flags & 0x80 != 0; // prev packet XOR parity appended
      let has_fec2 = flags & 0x40 != 0; // prev-prev packet XOR parity appended
      
      let format = hifi_core::dsp::AudioFormat::from_tag(flags);
      ring.stream_bit_depth.store(format as u8, Ordering::Relaxed);
      
      // Read 24-bit sample rate code (little-endian)
      let sample_rate = (packet[1] as u32) | ((packet[2] as u32) << 8) | ((packet[3] as u32) << 16);
      if sample_rate > 0 {
          ring.stream_sample_rate.store(sample_rate, Ordering::Relaxed);
      }
      
      let payload_start = 16usize;
      if packet.len() <= payload_start { return; }
      let full_payload = &packet[payload_start..];
  
      let primary = if format as u8 == 5 && full_payload.len() >= 2 {
          let len = u16::from_le_bytes([full_payload[0], full_payload[1]]) as usize;
          if full_payload.len() >= 2 + len {
              &full_payload[2..2+len]
          } else {
              full_payload
          }
      } else {
          full_payload
      };
      
      hifi_core::dsp::decode_and_push(primary, format, ring, opus_decoder);
  }
  
  fn read_full(stream: &mut TcpStream, buf: &mut [u8], is_running: &AtomicBool) -> std::io::Result<()> {
      let mut total = 0;
      while total < buf.len() && is_running.load(Ordering::Relaxed) {
          match stream.read(&mut buf[total..]) {
              Ok(0) => return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "EOF")),
              Ok(n) => total += n,
              Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                  // Yield to prevent CPU spinning on timeout
                  std::thread::sleep(Duration::from_millis(5));
              }
              Err(e) => return Err(e),
          }
      }
      if !is_running.load(Ordering::Relaxed) {


