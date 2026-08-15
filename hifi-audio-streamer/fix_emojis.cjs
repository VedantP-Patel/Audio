const fs = require('fs');

const files = ['src/broadcaster.html', 'src/receiver.html', 'src/index.html'];
for (const f of files) {
    if (!fs.existsSync(f)) continue;
    let content = fs.readFileSync(f, 'utf8');
    
    content = content.replace(/Ã°Å¸â€™Â»/g, '💻');
    content = content.replace(/Ã°Å¸Å½Â¤/g, '🎤');
    content = content.replace(/Ã¢Å¡â„¢Ã¯Â¸Â/g, '⚙️');
    content = content.replace(/Ã¢Å¡Â¡/g, '⚡');
    content = content.replace(/Ã°Å¸â€Â¥/g, '🔥');
    content = content.replace(/Ã°Å¸â€™Å½/g, '💎');
    content = content.replace(/Ã°Å¸Å¡â‚¬/g, '🚀');
    content = content.replace(/Ã°Å¸Å½Âµ/g, '🎵');
    content = content.replace(/Ã°Å¸â€™Â¿/g, '💿');
    content = content.replace(/Ã¢â€žÂ¢/g, '™');
    content = content.replace(/Ã‚/g, '');
    content = content.replace(/Ã¢â‚¬â€œ/g, '—');
    content = content.replace(/Ã¢â‚¬Â¢/g, '•');
    content = content.replace(/AAA.A,A,,A,A/g, '💻');
    content = content.replace(/AAA.A,A,,A,A/g, '💻');
    content = content.replace(/AA,AœA/g, '🔊');
    
    fs.writeFileSync(f, content, 'utf8');
}
console.log('Emojis fixed.');
