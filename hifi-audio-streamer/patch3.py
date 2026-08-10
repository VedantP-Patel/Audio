import sys

def modify_lib():
    with open('dsp-kernel/src/lib.rs', 'r', encoding='utf-8') as f:
        content = f.read()

    # Remove the bad one
    content = content.replace("mod fat_kernel;\npub use fat_kernel::*;\n\n", "")
    
    # Put it after extern crate alloc;
    target = "extern crate alloc;"
    insertion = "extern crate alloc;\nmod fat_kernel;\npub use fat_kernel::*;\n"
    new_content = content.replace(target, insertion)
    
    with open('dsp-kernel/src/lib.rs', 'w', encoding='utf-8') as f:
        f.write(new_content)

if __name__ == '__main__':
    modify_lib()
