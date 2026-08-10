import sys

def modify_lib():
    with open('dsp-kernel/src/lib.rs', 'r', encoding='utf-8') as f:
        content = f.read()

    new_content = "mod fat_kernel;\npub use fat_kernel::*;\n" + content

    target = "    fn init_true_peak_table(&mut self) {"
    
    insertion = '''
    pub fn push_stereo(&mut self, l: f32, r: f32) {
        let mask = self.capacity - 1;
        let idx = self.write_idx & mask;
        self.ring_l[idx] = l;
        self.ring_r[idx] = r;
        self.write_idx = (self.write_idx + 1) & mask;
    }

'''
    
    new_content = new_content.replace(target, insertion + target)
    
    with open('dsp-kernel/src/lib.rs', 'w', encoding='utf-8') as f:
        f.write(new_content)

if __name__ == '__main__':
    modify_lib()
