import sys

def modify_core():
    with open('hifi-core/src/dsp.rs', 'r', encoding='utf-8') as f:
        content = f.read()

    to_remove = """    pub fn get_volume(&self) -> f32 {
        f32::from_bits(self.target_vol_bits.load(Ordering::Relaxed))
    }

    pub fn post_update(&self, update: PendingCoeffUpdate) {
        if let Ok(mut guard) = self.pending_coeffs.lock() {
            *guard = Some(update);
        }
    }

    pub fn take_pending_update(&self) -> Option<PendingCoeffUpdate> {
        if let Ok(mut guard) = self.pending_coeffs.try_lock() {
            guard.take()
        } else {
            None
        }
    }"""
    content = content.replace(to_remove, "")
    
    to_remove2 = """    pub fn get_volume(&self) -> f32 {
        f32::from_bits(self.target_vol_bits.load(Ordering::Relaxed))
    }

    pub fn set_dsp_update(&self, update: PendingCoeffUpdate) {
        if let Ok(mut guard) = self.pending_coeffs.lock() {
            *guard = Some(update);
        }
    }

    pub fn take_pending_update(&self) -> Option<PendingCoeffUpdate> {
        if let Ok(mut guard) = self.pending_coeffs.try_lock() {
            guard.take()
        } else {
            None
        }
    }"""
    content = content.replace(to_remove2, "")

    with open('hifi-core/src/dsp.rs', 'w', encoding='utf-8') as f:
        f.write(content)

if __name__ == '__main__':
    modify_core()
