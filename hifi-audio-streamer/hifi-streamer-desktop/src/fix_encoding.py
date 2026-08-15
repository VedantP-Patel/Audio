with open('src/lib.rs', 'r', encoding='cp1252') as f:
    content = f.read()

content = content.replace(chr(151), "-")

with open('src/lib.rs', 'w', encoding='utf-8') as f:
    f.write(content)
