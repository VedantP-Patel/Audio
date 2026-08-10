import sys

def modify_lib():
    with open('dsp-kernel/src/fat_kernel.rs', 'r', encoding='utf-8') as f:
        content = f.read()

    target = "use alloc::vec;"
    insertion = "use alloc::vec;\nuse alloc::format;\n"
    new_content = content.replace(target, insertion)
    
    with open('dsp-kernel/src/fat_kernel.rs', 'w', encoding='utf-8') as f:
        f.write(new_content)

if __name__ == '__main__':
    modify_lib()
