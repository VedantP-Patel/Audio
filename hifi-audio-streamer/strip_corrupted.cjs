const fs = require('fs');

const files = ['src/broadcaster.html', 'src/receiver.html', 'src/index.html', 'src/main-broadcaster.ts', 'src/main-receiver.ts'];
for (const f of files) {
    if (!fs.existsSync(f)) continue;
    let content = fs.readFileSync(f, 'utf8');
    
    // Replace all weird high-ascii and unicode mojibake with nothing
    // We will keep standard ASCII (\x00-\x7F) and some common punctuation like em-dash
    // Because emojis are completely mangled beyond repair in the git history
    content = content.replace(/[^\x00-\x7F—•™®©]/g, '');
    
    fs.writeFileSync(f, content, 'utf8');
}
console.log('Stripped all corrupted characters.');

