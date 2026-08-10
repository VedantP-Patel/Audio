import sys
import re

def modify_lib():
    with open('hifi-streamer-desktop/src/lib.rs', 'r', encoding='utf-8') as f:
        content = f.read()

    # Pre-compute TPDF table
    tpdf_init = """
                let udp = Arc::new(udp);
                let udp_clone = udp.clone();
                let stop = stop_flag.clone();
                
                // --- SPSC Lock-Free Network Queue ---
                let queue = Arc::new(crossbeam_queue::ArrayQueue::<Vec<u8>>::new(1024));
                let queue_clone = queue.clone();
                
                let stop_net = stop_flag.clone();
                std::thread::spawn(move || {
                    while stop_net.load(Ordering::Relaxed) {
                        if let Some(packet) = queue.pop() {
                            let _ = udp.send(&packet);
                        } else {
                            std::thread::yield_now();
                        }
                    }
                });

                let format_str = format_str.clone();
"""
    content = content.replace("let udp = Arc::new(udp);\n                let udp_clone = udp.clone();\n                let stop = stop_flag.clone();\n\n                let format_str = format_str.clone();", tpdf_init)
    
    tpdf_arrays = """
                let mut prev_payload1 = vec![0u8; 0];
                let mut prev_payload2 = vec![0u8; 0];
                let mut packet_buf = vec![0u8; 4096];
                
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
                let mut dither_idx = 0usize;
"""
    
    content = re.sub(r"let mut prev_payload1.*?\n.*?\n.*?\n.*?\n.*?let mut lcg_state: u32 = 0x12345678;\n", tpdf_arrays, content, flags=re.DOTALL)
    
    # Replace int24 processing
    int24_old = """
                            4 => { // Int24 + TPDF
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise1 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise2 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                let dither_l = noise1 - noise2;
                                
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise3 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise4 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                let dither_r = noise3 - noise4;
                                
                                let l_i = (l.clamp(-1.0, 1.0) * 8388607.0 + dither_l) as i32;
                                let r_i = (r.clamp(-1.0, 1.0) * 8388607.0 + dither_r) as i32;
"""
    int24_new = """
                            4 => { // Int24 + TPDF (Pre-computed)
                                let dither_l = tpdf_table[dither_idx & 0xFFFF];
                                let dither_r = tpdf_table[(dither_idx + 1) & 0xFFFF];
                                dither_idx = dither_idx.wrapping_add(2);
                                
                                let l_i = (l.clamp(-1.0, 1.0) * 8388607.0 + dither_l) as i32;
                                let r_i = (r.clamp(-1.0, 1.0) * 8388607.0 + dither_r) as i32;
"""
    content = content.replace(int24_old, int24_new)
    
    # Replace int16 processing
    int16_old = """
                            0 => { // Int16 + TPDF
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise1 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise2 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                let dither_l = noise1 - noise2;
                                
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise3 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise4 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                let dither_r = noise3 - noise4;

                                let l_i = (l.clamp(-1.0, 1.0) * 32767.0 + dither_l) as i16;
                                let r_i = (r.clamp(-1.0, 1.0) * 32767.0 + dither_r) as i16;
"""
    int16_new = """
                            0 => { // Int16 + TPDF (Pre-computed)
                                let dither_l = tpdf_table[dither_idx & 0xFFFF];
                                let dither_r = tpdf_table[(dither_idx + 1) & 0xFFFF];
                                dither_idx = dither_idx.wrapping_add(2);

                                let l_i = (l.clamp(-1.0, 1.0) * 32767.0 + dither_l) as i16;
                                let r_i = (r.clamp(-1.0, 1.0) * 32767.0 + dither_r) as i16;
"""
    content = content.replace(int16_old, int16_new)
    
    # Replace udp_clone.send
    content = content.replace("let _ = udp_clone.send(&packet_buf[..packet_size]);", "let _ = queue_clone.force_push(packet_buf[..packet_size].to_vec());")
    
    with open('hifi-streamer-desktop/src/lib.rs', 'w', encoding='utf-8') as f:
        f.write(content)

if __name__ == '__main__':
    modify_lib()
