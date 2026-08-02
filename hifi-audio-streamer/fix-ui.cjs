const fs = require('fs');

let pb = fs.readFileSync('src/main-broadcaster.ts', 'utf8');
if (!pb.includes("import { io }")) {
    pb = pb.replace("import { RingBuffer } from './audio/RingBuffer.js';", "import { RingBuffer } from './audio/RingBuffer.js';\nimport { io } from 'socket.io-client';");
}
pb += `\n// Expose for HTML onclick handlers
window.copyUrl = copyUrl;
window.copyAllUrls = copyAllUrls;
window.toggleQr = toggleQr;
window.switchMobView = switchMobView;
window.filterChannels = filterChannels;
window.toggleTheme = toggleTheme;
window.toggleNativeDaemonConnection = toggleNativeDaemonConnection;
window.openSidebar = openSidebar;
window.closeSidebar = closeSidebar;
window.switchNavTab = switchNavTab || null;
window.applyDspPreset = applyDspPreset || null;
window.copyPin = copyPin || null;
window.stopBroadcast = stopBroadcast || null;
window.startBroadcast = startBroadcast || null;
`;
pb = pb.replace(/margin:\s*1/g, "margin: 4");
fs.writeFileSync('src/main-broadcaster.ts', pb);

let pr = fs.readFileSync('src/main-receiver.ts', 'utf8');
if (!pr.includes("import { io }")) {
    pr = pr.replace("import { RingBuffer } from './audio/RingBuffer.js';", "import { RingBuffer } from './audio/RingBuffer.js';\nimport { io } from 'socket.io-client';");
}
pr += `\n// Expose for HTML onclick handlers
window.toggleTheme = toggleTheme || null;
window.switchMobView = switchMobView || null;
window.openSidebar = openSidebar || null;
window.closeSidebar = closeSidebar || null;
window.switchNavTab = switchNavTab || null;
window.joinRoom = joinRoom || null;
window.copyPin = copyPin || null;
window.toggleWavRecording = typeof toggleWavRecording !== 'undefined' ? toggleWavRecording : null;
window.switchVizMode = typeof switchVizMode !== 'undefined' ? switchVizMode : null;
window.selectComboTheme = typeof selectComboTheme !== 'undefined' ? selectComboTheme : null;
`;
fs.writeFileSync('src/main-receiver.ts', pr);
console.log("Fixed!");
