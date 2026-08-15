with open('src/lib.rs', 'r', encoding='utf-8') as f:
    lines = f.read().split('\n')

for i, line in enumerate(lines):
    if 'std::thread::spawn({' in line:
        start_idx = i
        break
for i, line in enumerate(lines[start_idx:]):
    if '}); // end thread spawn' in line:
        end_idx = start_idx + i
        break

sub_lines = lines[start_idx:end_idx+1]
balance = 0
with open('examples/brace_output.txt', 'w', encoding='utf-8') as out:
    for j, line in enumerate(sub_lines):
        for char in line:
            if char == '{': balance += 1
            elif char == '}': balance -= 1
        out.write(f"{start_idx+j+1}: {balance} | {line}\n")
