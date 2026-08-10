import sys

def modify_lib():
    with open('dsp-kernel/src/lib.rs', 'r', encoding='utf-8') as f:
        content = f.read()

    new_content = content.replace("mod fat_kernel;\npub use fat_kernel::*;\n", "")
    
    target = "pub struct DspKernel {"
    insertion = "mod fat_kernel;\npub use fat_kernel::*;\n\n"
    new_content = new_content.replace(target, insertion + target)
    
    with open('dsp-kernel/src/lib.rs', 'w', encoding='utf-8') as f:
        f.write(new_content)

if __name__ == '__main__':
    modify_lib()
