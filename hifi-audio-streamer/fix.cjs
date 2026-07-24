const fs = require('fs');

const fixHtml = (file) => {
    let content = fs.readFileSync(file, 'utf8');
    // Replace the specific line causing trouble by completely overwriting it
    content = content.replace(/.*Dark Mode Neumorphic Tokens.*/g, '/* -- Dark Mode Neumorphic Tokens -- */');
    fs.writeFileSync(file, content, 'utf8');
};

fixHtml('src/index.html');
fixHtml('src/broadcaster.html');

let receiver = fs.readFileSync('src/main-receiver.ts', 'utf8');
receiver = receiver.replace('const canvas = document.getElementById("visualizerCanvas");', 'let canvas = document.getElementById("visualizerCanvas");');
fs.writeFileSync('src/main-receiver.ts', receiver, 'utf8');
