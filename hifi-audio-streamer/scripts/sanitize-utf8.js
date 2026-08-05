import fs from 'fs';
import path from 'path';

const files = [
    'src/broadcaster.html',
    'src/index.html',
    'src/main-receiver.ts',
    'src/main-broadcaster.ts'
];

for (const file of files) {
    const fullPath = path.resolve(file);
    if (!fs.existsSync(fullPath)) continue;
    let content = fs.readFileSync(fullPath, 'utf8');
    
    // Remove ASCII control characters (except \r, \n, \t) and C1 control characters (\u0080-\u009F)
    let cleaned = content.replace(/[\x00-\x08\x0B\x0C\x0E-\x1F\x7F\u0080-\u009F]/g, '');
    
    // Replace double-encoded mojibake strings like 'ÃƒÂ°Ã…Â¸...' or 'Ã¢â€ â‚¬' with standard text/emojis
    cleaned = cleaned
        .replace(/\/\*\s*Ã[^*]*\*\//g, '/* Section */')
        .replace(/Ãƒ[^\s<"']+/g, '');

    if (cleaned !== content) {
        fs.writeFileSync(fullPath, cleaned, 'utf8');
        console.log(`Sanitized control characters and mojibake in ${file}`);
    } else {
        console.log(`No control characters found in ${file}`);
    }
}
