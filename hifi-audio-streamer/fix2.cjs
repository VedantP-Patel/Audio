const fs = require('fs');

const fixHtml = (file) => {
    let content = fs.readFileSync(file, 'utf8');
    content = content.replace(/.*Light Mode Neumorphic Tokens.*/g, '/* -- Light Mode Neumorphic Tokens -- */');
    fs.writeFileSync(file, content, 'utf8');
};
fixHtml('src/index.html');
fixHtml('src/broadcaster.html');

let receiver = fs.readFileSync('src/main-receiver.ts', 'utf8');
receiver = receiver.replace(/const canvas = /g, 'let canvas = ');
fs.writeFileSync('src/main-receiver.ts', receiver, 'utf8');
