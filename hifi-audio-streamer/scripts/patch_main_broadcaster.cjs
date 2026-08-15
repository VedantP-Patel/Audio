const fs = require('fs');
let code = fs.readFileSync('src/main-broadcaster.ts', 'utf8').replace(/\r\n/g, '\n');

const helperCode = `
        function updateBypassHelperText(isChecked) {
            const el = document.getElementById('bypassHelperText');
            if (!el) return;
            if (isChecked) {
                el.innerHTML = '<strong>Active:</strong> Direct UDP Multicast to Desktop &amp; Native Android Receiver. <em>(Uncheck to stream to mobile web browsers).</em>';
                if (el.parentElement) {
                    el.parentElement.style.background = 'rgba(245, 158, 11, 0.08)';
                    el.parentElement.style.borderColor = 'rgba(245, 158, 11, 0.25)';
                }
            } else {
                el.innerHTML = '<strong>Active:</strong> Universal Web Mode (WebTransport / WebSockets) streaming losslessly to all mobile &amp; browser listeners.';
                if (el.parentElement) {
                    el.parentElement.style.background = 'rgba(6, 182, 212, 0.08)';
                    el.parentElement.style.borderColor = 'rgba(6, 182, 212, 0.25)';
                }
            }
        }
        window.updateBypassHelperText = updateBypassHelperText;
`;

if (!code.includes('updateBypassHelperText')) {
    code = code.replace("window.addEventListener('load', () => {", helperCode + "\n        window.addEventListener('load', () => {");
    fs.writeFileSync('src/main-broadcaster.ts', code, 'utf8');
    console.log('Successfully added updateBypassHelperText to main-broadcaster.ts');
} else {
    console.log('updateBypassHelperText already present');
}
