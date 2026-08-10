import sys
import re

def modify_receiver():
    with open('native-receiver/rust-core/src/lib.rs', 'r', encoding='utf-8') as f:
        content = f.read()
    
    # 1. EngineContext definition
    old_engine_context = """struct EngineContext {
    stream: oboe::AudioStreamAsync<oboe::Output, MyAudioCallback>,
    is_running: Arc<AtomicBool>,
    conn_state: Arc<AtomicUsize>,
    ring: Arc<AudioRingBuffer>,
    dsp_mutex: Arc<Mutex<DspEngine>>,
    // C6 FIX: Lock-free DSP parameter channel shared with JNI setters
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
    // C1 FIX: Store the UDP thread handle so stopEngine can join it before freeing memory
    udp_thread: Option<JoinHandle<()>>,
    e2ee_key: Arc<RwLock<Option<[u8; 32]>>>,
}"""
    new_engine_context = """struct EngineContext {
    stream: oboe::AudioStreamAsync<oboe::Output, MyAudioCallback>,
    is_running: Arc<AtomicBool>,
    conn_state: Arc<AtomicUsize>,
    ring: Arc<AudioRingBuffer>,
    // C6 FIX: Lock-free DSP parameter channel shared with JNI setters
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
    // C1 FIX: Store the UDP thread handle so stopEngine can join it before freeing memory
    udp_thread: Option<JoinHandle<()>>,
    e2ee_key: Arc<RwLock<Option<[u8; 32]>>>,
}"""
    content = content.replace(old_engine_context, new_engine_context)
    
    # 2. MyAudioCallback definition
    old_audio_callback = """struct MyAudioCallback {
    ring: Arc<AudioRingBuffer>,
    dsp: Arc<Mutex<DspEngine>>,
    // C6 FIX: Read hot-path volume atomically without locking the DSP mutex
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
    asrc: Option<asrc::AsrcPllEngine>,
    smoothed_buffered_frames: f32,
    sigma_jitter_frames: f32,
    current_chunk: Option<(Vec<f64>, usize)>,
}"""
    new_audio_callback = """struct MyAudioCallback {
    ring: Arc<AudioRingBuffer>,
    dsp: DspEngine,
    // C6 FIX: Read hot-path volume atomically without locking the DSP mutex
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
    asrc: Option<asrc::AsrcPllEngine>,
    smoothed_buffered_frames: f32,
    sigma_jitter_frames: f32,
    current_chunk: Option<(Vec<f64>, usize)>,
}"""
    content = content.replace(old_audio_callback, new_audio_callback)
    
    # 3. MyAudioCallback on_audio_ready DSP processing
    old_audio_ready = """        if let Ok(mut dsp) = self.dsp.try_lock() {
            let new_vol = self.pending_params.get_volume();
            dsp.set_target_volume(new_vol);

            if let Some(update) = self.pending_params.take_pending_update() {
                dsp.set_eq_enabled(update.eq_enabled);
                dsp.set_eq_gains(&update.gains);
                dsp.set_spatializer_enabled(update.spatializer_enabled);
                dsp.set_normalizer_enabled(update.normalizer_enabled);
            }

            let mut max_amp: f32 = 0.0;
            let asrc_engine = self.asrc.as_mut().unwrap();
            
            for frame in audio_data.iter_mut() {
                let (l_f64, r_f64) = asrc_engine.process_sample(|| {
                    self.ring.pop_stereo(&mut self.current_chunk)
                });
                
                let (proc_l, proc_r) = dsp.process_64bit(l_f64, r_f64);
                
                frame.0 = proc_l as f32;
                frame.1 = proc_r as f32;

                let amp = frame.0.abs().max(frame.1.abs());
                if amp > max_amp { max_amp = amp; }
            }

            let prev = f32::from_bits(self.visualizer_data.load(Ordering::Relaxed));
            let new_val = if max_amp > prev { max_amp } else { prev * 0.9 };
            self.visualizer_data.store(new_val.to_bits(), Ordering::Relaxed);
        } else {
            let asrc_engine = self.asrc.as_mut().unwrap();
            for frame in audio_data.iter_mut() {
                let (l, r) = asrc_engine.process_sample(|| {
                    self.ring.pop_stereo(&mut self.current_chunk)
                });
                frame.0 = l as f32;
                frame.1 = r as f32;
            }
        }"""
    new_audio_ready = """        {
            let new_vol = self.pending_params.get_volume();
            self.dsp.set_target_volume(new_vol);

            let update = self.pending_params.take_pending_update();
            self.dsp.set_eq_enabled(update.eq_enabled);
            if let Some(gains) = update.gains {
                self.dsp.set_eq_gains(&gains);
            }
            self.dsp.set_spatializer_enabled(update.spatializer_enabled);
            self.dsp.set_normalizer_enabled(update.normalizer_enabled);

            let mut max_amp: f32 = 0.0;
            let asrc_engine = self.asrc.as_mut().unwrap();
            
            for frame in audio_data.iter_mut() {
                let (l_f64, r_f64) = asrc_engine.process_sample(|| {
                    self.ring.pop_stereo(&mut self.current_chunk)
                });
                
                let (proc_l, proc_r) = self.dsp.process_64bit(l_f64, r_f64);
                
                frame.0 = proc_l as f32;
                frame.1 = proc_r as f32;

                let amp = frame.0.abs().max(frame.1.abs());
                if amp > max_amp { max_amp = amp; }
            }

            let prev = f32::from_bits(self.visualizer_data.load(Ordering::Relaxed));
            let new_val = if max_amp > prev { max_amp } else { prev * 0.9 };
            self.visualizer_data.store(new_val.to_bits(), Ordering::Relaxed);
        }"""
    content = content.replace(old_audio_ready, new_audio_ready)
    
    # 4. EngineContext creation
    old_engine_create = """    let dsp_engine = Arc::new(Mutex::new(DspEngine::new(48000.0)));
    // C6 FIX: Create shared lock-free parameter channel
    let pending_params = Arc::new(PendingDspParams::new());"""
    new_engine_create = """    // C6 FIX: Create shared lock-free parameter channel
    let pending_params = Arc::new(PendingDspParams::new());"""
    content = content.replace(old_engine_create, new_engine_create)
    
    old_engine_context_init = """    let callback = MyAudioCallback {
        ring: Arc::clone(&ring),
        dsp: Arc::clone(&dsp_engine),
        pending_params: Arc::clone(&pending_params),
        visualizer_data: Arc::clone(&visualizer_data),
        asrc: None,
        smoothed_buffered_frames: 2880.0,
        sigma_jitter_frames: 0.0,
        current_chunk: None,
    };"""
    new_engine_context_init = """    let callback = MyAudioCallback {
        ring: Arc::clone(&ring),
        dsp: DspEngine::new(48000.0),
        pending_params: Arc::clone(&pending_params),
        visualizer_data: Arc::clone(&visualizer_data),
        asrc: None,
        smoothed_buffered_frames: 2880.0,
        sigma_jitter_frames: 0.0,
        current_chunk: None,
    };"""
    content = content.replace(old_engine_context_init, new_engine_context_init)
    
    # Remove Mutex try_lock from actual_rate logic
    old_actual_rate = """        Ok(mut stream) => {
            let actual_rate = stream.get_sample_rate() as f64;
            if actual_rate > 0.0 {
                if let Ok(mut dsp) = dsp_engine.lock() {
                    *dsp = DspEngine::new(actual_rate);
                    log::info!("Initialized DSP engine for native sample rate: {} Hz", actual_rate);
                }
            }"""
    new_actual_rate = """        Ok(mut stream) => {
            let actual_rate = stream.get_sample_rate() as f64;
            // DspEngine will be internally adjusted in the audio callback if sample rate changes.
"""
    content = content.replace(old_actual_rate, new_actual_rate)
    
    old_engine_context_box = """            let context = Box::new(EngineContext {
                stream,
                is_running,
                conn_state,
                ring,
                dsp_mutex: dsp_engine,
                pending_params,
                visualizer_data,
                udp_thread: Some(udp_thread),
                e2ee_key,
            });"""
    new_engine_context_box = """            let context = Box::new(EngineContext {
                stream,
                is_running,
                conn_state,
                ring,
                pending_params,
                visualizer_data,
                udp_thread: Some(udp_thread),
                e2ee_key,
            });"""
    content = content.replace(old_engine_context_box, new_engine_context_box)

    # 5. JNI Mutex references
    old_seteq = """                // Read current spatializer/normalizer state from DSP to preserve them
                let (sp, norm) = if let Ok(dsp) = context.dsp_mutex.try_lock() {
                    (dsp.spatializer.enabled, dsp.normalizer.enabled)
                } else {
                    (false, false)
                };
                context.pending_params.post_update(PendingDspUpdate {
                    eq_enabled: enabled != 0,
                    gains: buf,
                    spatializer_enabled: sp,
                    normalizer_enabled: norm,
                });"""
    new_seteq = """                context.pending_params.set_eq_enabled(enabled != 0);
                let mut fixed_gains = [0.0; 10];
                fixed_gains[..count.min(10)].copy_from_slice(&buf[..count.min(10)]);
                context.pending_params.set_eq_gains(fixed_gains);"""
    content = content.replace(old_seteq, new_seteq)

    old_setspat = """        unsafe {
            let context = &*(handle as *const EngineContext);
            let (eq, norm, mut gains) = if let Ok(dsp) = context.dsp_mutex.try_lock() {
                let mut g = vec![0.0f32; 10];
                for i in 0..10 { g[i] = dsp.eq.gains[i]; }
                (dsp.eq.enabled, dsp.normalizer.enabled, g)
            } else {
                (false, false, vec![0.0f32; 10])
            };
            
            context.pending_params.post_update(PendingDspUpdate {
                eq_enabled: eq,
                gains,
                spatializer_enabled: enabled != 0,
                normalizer_enabled: norm,
            });
        }"""
    new_setspat = """        unsafe {
            let context = &*(handle as *const EngineContext);
            context.pending_params.set_spatializer_enabled(enabled != 0);
        }"""
    content = content.replace(old_setspat, new_setspat)

    old_setnorm = """        unsafe {
            let context = &*(handle as *const EngineContext);
            let (eq, sp, mut gains) = if let Ok(dsp) = context.dsp_mutex.try_lock() {
                let mut g = vec![0.0f32; 10];
                for i in 0..10 { g[i] = dsp.eq.gains[i]; }
                (dsp.eq.enabled, dsp.spatializer.enabled, g)
            } else {
                (false, false, vec![0.0f32; 10])
            };
            
            context.pending_params.post_update(PendingDspUpdate {
                eq_enabled: eq,
                gains,
                spatializer_enabled: sp,
                normalizer_enabled: enabled != 0,
            });
        }"""
    new_setnorm = """        unsafe {
            let context = &*(handle as *const EngineContext);
            context.pending_params.set_normalizer_enabled(enabled != 0);
        }"""
    content = content.replace(old_setnorm, new_setnorm)

    with open('native-receiver/rust-core/src/lib.rs', 'w', encoding='utf-8') as f:
        f.write(content)

if __name__ == '__main__':
    modify_receiver()
