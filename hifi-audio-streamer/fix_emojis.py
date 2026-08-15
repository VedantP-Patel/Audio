import os
import re

files = ['src/broadcaster.html', 'src/receiver.html', 'src/index.html']
for f in files:
    if not os.path.exists(f): continue
    with open(f, 'r', encoding='utf-8') as file:
        content = file.read()
    
    # Common replacements observed in the screenshots
    content = content.replace('ðŸ’»', '??')
    content = content.replace('ðŸŽ¤', '??')
    content = content.replace('âš™ï¸�', '??')
    content = content.replace('âš¡', '?')
    content = content.replace('ðŸ�¥', '??')
    content = content.replace('ðŸ’Ž', '??')
    content = content.replace('ðŸš€', '??')
    content = content.replace('ðŸŽµ', '??')
    content = content.replace('ðŸ’¿', '??')
    content = content.replace('â„¢', '�')
    content = content.replace('Â', '')
    content = content.replace('â€“', '�')
    content = content.replace('â€¢', '�')
    content = content.replace('AAA.A,A,,A,A', '??')
    
    with open(f, 'w', encoding='utf-8') as file:
        file.write(content)
print('Emojis fixed.')
