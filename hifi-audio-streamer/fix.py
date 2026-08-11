import sys

with open(r'd:\Audio\hifi-audio-streamer\native-receiver\rust-core\src\lib.rs', 'r', encoding='utf-8') as f:
    text = f.read()

# Fix 1: MyAudioCallback struct
text = text.replace('current_chunk: Option<(Vec<f64>, u64, usize)>', 'current_chunk: Option<(Vec<f64>, usize)>')

# Fix 2: pop_stereo call
text = text.replace('self.ring.pop_stereo(&mut self.current_chunk);', 'self.ring.pop_stereo(&mut self.current_chunk, &mut (0.0, 0.0));')

# Fix 3: decode_and_push definition
text = text.replace('fn decode_and_push(payload: &[u8], format: AudioFormat, ring: &AudioRingBuffer, pts: u64)', 'fn decode_and_push(payload: &[u8], format: AudioFormat, ring: &AudioRingBuffer)')

# Fix 4: push_chunk call
text = text.replace('ring.push_chunk(decoded, pts);', 'ring.push_chunk(decoded);')

# Fix 5: read_full sleep -> continue
read_full_old = '''            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                // Yield to prevent CPU spinning on timeout
                std::thread::sleep(Duration::from_millis(5));
            }'''
read_full_new = '''            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                continue;
            }'''
text = text.replace(read_full_old, read_full_new)

# Fix 6: set_nonblocking(false)
nodelay_old = '''                    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
                    let _ = stream.set_nodelay(true); // Disable Nagle's algorithm for low latency'''
nodelay_new = '''                    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
                    let _ = stream.set_nodelay(true); // Disable Nagle's algorithm for low latency
                    let _ = stream.set_nonblocking(false); // Ensure blocking mode for read_timeout'''
text = text.replace(nodelay_old, nodelay_new)

# Fix 7: last_seq usage
text = text.replace('let last_seq = ring.last_seq.load(Ordering::Relaxed);\n', '')
text = text.replace('ring.last_seq.store(seq, Ordering::Relaxed);\n', '')

# Fix 8: decode_and_push call
text = text.replace('decode_and_push(primary, format, ring, pts);', 'decode_and_push(primary, format, ring);')

# Fix 9: Add setMinBufferFrames
new_jni = '''
// H7 FIX: New JNI function to configure the jitter buffer minimum at runtime.
#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setMinBufferFrames(
    _env: JNIEnv, _class: JClass, handle: jlong, frames: jint,
) {
    if handle != 0 && frames > 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            context.ring.target_buffer_ms.store(frames as u64, Ordering::Relaxed);
        }
    }
}
'''
text += new_jni

# Fix 10: Clock Sync Thread removal
import re
text = re.sub(r'// Phase 1 \(Clock Sync\): Spawn PTP-Lite UDP Client.*?}\);\n', '', text, flags=re.DOTALL)

with open(r'd:\Audio\hifi-audio-streamer\native-receiver\rust-core\src\lib.rs', 'w', encoding='utf-8') as f:
    f.write(text)
