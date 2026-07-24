// Dedicated Web Worker for OffscreenCanvas Visualizer & FFT Rendering (Phase 1 / Q3 2026)
// Isolates heavy 2D/WebGL canvas operations from the audio processing and UI main threads.

try { importScripts('./webgpu-waterfall.js'); } catch(e) { console.warn("Failed to load webgpu-waterfall.js", e); }
try { importScripts('./webgl-waterfall.js'); } catch(e) { console.warn("Failed to load webgl-waterfall.js", e); }
let webGpu = null;
let webGl = null;
let useWebGPU = false;
let useWebGL = false;

let ctx = null;
let canvasWidth = 800;
let canvasHeight = 250;
let isHidden = false;
let isPlaying = false;
let sampleRate = 48000;
let timeData = new Float32Array(512);
let timeDataL = new Float32Array(512);
let timeDataR = new Float32Array(512);
let freqData = new Uint8Array(256);
let theme = 'dark';
let combo = 'aurora';
let vizMode = 'bars';
let phaseCorrelation = 1.0;
let lufsIntegrated = -24.0;
let waterfallHistory = [];
const MAX_WATERFALL_ROWS = 75;
let timelineHistory = [];
const MAX_TIMELINE_POINTS = 300;
let animId = null;

self.onmessage = function(e) {
    const data = e.data;
    if (!data) return;

    if (data.command === 'init') {
        const offscreen = data.offscreenCanvas;
        if (offscreen) {
            ctx = offscreen.getContext('2d', { alpha: false });
            canvasWidth = offscreen.width || 800;
            canvasHeight = offscreen.height || 250;
            
            const gpuCanvas = data.webgpuCanvas;
            if (gpuCanvas) {
                if (typeof WebGPUWaterfall !== 'undefined' && navigator.gpu) {
                    webGpu = new WebGPUWaterfall();
                    webGpu.init(gpuCanvas).then(() => {
                        useWebGPU = true;
                        console.log("[Worker] WebGPU 3D Waterfall active.");
                    }).catch(e => {
                        console.log("[Worker] WebGPU init failed: ", e);
                    });
                } else if (typeof WebGLWaterfall !== 'undefined') {
                    webGl = new WebGLWaterfall();
                    webGl.init(gpuCanvas).then(() => {
                        useWebGL = true;
                        console.log("[Worker] WebGL 2.0 3D Waterfall Fallback active.");
                    }).catch(e => {
                        console.log("[Worker] WebGL fallback failed: ", e);
                    });
                }
            }
            
            startLoop();
            self.postMessage({ type: 'ready' });
        }
    } else if (data.command === 'set-hidden') {
        isHidden = !!data.hidden;
        if (isHidden && animId) {
            _caf(animId);
            animId = null;
        } else if (!isHidden && !animId && ctx) {
            startLoop();
        }
    } else if (data.command === 'update-data') {
        if (data.timeData) timeData = data.timeData;
        if (data.timeDataL) timeDataL = data.timeDataL;
        if (data.timeDataR) timeDataR = data.timeDataR;
        if (data.freqData) freqData = data.freqData;
        if (typeof data.isPlaying !== 'undefined') isPlaying = data.isPlaying;
        if (data.sampleRate) sampleRate = data.sampleRate;
        if (data.theme) theme = data.theme;
        if (data.combo) combo = data.combo;
        if (data.vizMode) vizMode = data.vizMode;
        if (typeof data.phaseCorrelation !== 'undefined') phaseCorrelation = data.phaseCorrelation;
        if (typeof data.lufsIntegrated !== 'undefined') lufsIntegrated = data.lufsIntegrated;
        
        if (typeof data.bufferMs !== 'undefined') {
            timelineHistory.push({
                bufferMs: data.bufferMs,
                targetMs: data.targetMs || data.bufferMs,
                pqs: typeof data.pqs !== 'undefined' ? data.pqs : 1.0,
                tier: data.tier || 1
            });
            if (timelineHistory.length > MAX_TIMELINE_POINTS) timelineHistory.shift();
        }

        if (!isHidden && !animId && ctx) {
            startLoop();
        }
    } else if (data.command === 'set-mode') {
        if (data.vizMode) vizMode = data.vizMode;
    } else if (data.command === 'resize') {
        if (data.width && data.height && ctx) {
            canvasWidth = data.width;
            canvasHeight = data.height;
        }
    }
};

// FIX(M5): requestAnimationFrame is only available in OffscreenCanvas dedicated workers
// (Chrome 69+). In a classic worker context it is undefined, causing a ReferenceError that
// silently kills the visualizer loop. Provide a fallback using setTimeout at ~60fps.
const _raf = typeof requestAnimationFrame === 'function'
    ? (cb) => requestAnimationFrame(cb)
    : (cb) => setTimeout(cb, 16);
const _caf = typeof cancelAnimationFrame === 'function'
    ? (id) => cancelAnimationFrame(id)
    : (id) => clearTimeout(id);

function startLoop() {
    if (animId) _caf(animId);
    animId = null;
    function loop() {
        if (!isHidden && ctx) {
            renderFrame();
            animId = _raf(loop);
        } else {
            animId = null;
        }
    }
    animId = _raf(loop);
}

function getComboColors(comboName) {
    switch (comboName) {
        case 'cyberpunk': return { primary: '#f43f5e', secondary: '#ec4899', accent: '#fb7185' };
        case 'midnight': return { primary: '#38bdf8', secondary: '#818cf8', accent: '#60a5fa' };
        case 'obsidian': return { primary: '#10b981', secondary: '#059669', accent: '#34d399' };
        default: return { primary: '#06b6d4', secondary: '#3b82f6', accent: '#22d3ee' }; // aurora
    }
}

function renderFrame() {
    if (!ctx) return;
    const w = canvasWidth;
    const h = canvasHeight;

    // Background clear with subtle gradient fade
    ctx.fillStyle = theme === 'light' ? '#f8fafc' : '#0a0d14';
    ctx.fillRect(0, 0, w, h);

    if (!isPlaying) {
        // Draw idle center line
        ctx.strokeStyle = 'rgba(255,255,255,0.1)';
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.moveTo(0, h / 2);
        ctx.lineTo(w, h / 2);
        ctx.stroke();
        return;
    }

    const colors = getComboColors(combo);

    if (vizMode === 'waterfall') {
        if (useWebGPU && webGpu) {
            webGpu.pushData(freqData);
            webGpu.render(colors);
            return;
        } else if (useWebGL && webGl) {
            webGl.pushData(freqData);
            webGl.render(colors);
            return;
        }

        // Record current frequency row into circular rolling decay history
        waterfallHistory.unshift(new Uint8Array(freqData));
        if (waterfallHistory.length > MAX_WATERFALL_ROWS) {
            waterfallHistory.pop();
        }

        const rowHeight = Math.max(2, Math.ceil(h / MAX_WATERFALL_ROWS));
        const colWidth = w / freqData.length;

        for (let r = 0; r < waterfallHistory.length; r++) {
            const rowData = waterfallHistory[r];
            const y = r * rowHeight;
            for (let c = 0; c < rowData.length; c++) {
                const val = rowData[c] / 255.0;
                if (val < 0.05) continue;
                // Color mapping: low (blue/dark) -> mid (accent/purple) -> high (primary pink/gold)
                ctx.fillStyle = val > 0.7 ? colors.primary : (val > 0.35 ? colors.accent : colors.secondary);
                ctx.globalAlpha = Math.min(1.0, val * 1.3) * (1.0 - (r / MAX_WATERFALL_ROWS) * 0.6);
                ctx.fillRect(c * colWidth, y, colWidth + 1, rowHeight + 1);
            }
        }
        ctx.globalAlpha = 1.0;
        return;
    }

    if (vizMode === 'timeline') {
        // Draw Network Latency & PQS Timeline
        if (timelineHistory.length < 2) return;
        
        const ptW = w / MAX_TIMELINE_POINTS;
        const maxBuffer = Math.max(50, ...timelineHistory.map(d => d.bufferMs * 1.5));
        
        // Draw Target Line
        ctx.strokeStyle = 'rgba(255, 255, 255, 0.2)';
        ctx.setLineDash([5, 5]);
        ctx.beginPath();
        const lastTarget = timelineHistory[timelineHistory.length - 1].targetMs;
        const targetY = h - (lastTarget / maxBuffer) * h;
        ctx.moveTo(0, targetY);
        ctx.lineTo(w, targetY);
        ctx.stroke();
        ctx.setLineDash([]);
        
        // Draw Buffer Line
        ctx.strokeStyle = colors.primary;
        ctx.lineWidth = 2;
        ctx.beginPath();
        for (let i = 0; i < timelineHistory.length; i++) {
            const x = w - (timelineHistory.length - i) * ptW;
            const y = h - (timelineHistory.length > 0 ? (timelineHistory[i].bufferMs / maxBuffer) * h : 0);
            if (i === 0) ctx.moveTo(x, y);
            else ctx.lineTo(x, y);
        }
        ctx.stroke();
        
        // Draw PQS Area
        ctx.fillStyle = colors.secondary;
        ctx.globalAlpha = 0.2;
        ctx.beginPath();
        ctx.moveTo(w - timelineHistory.length * ptW, h);
        for (let i = 0; i < timelineHistory.length; i++) {
            const x = w - (timelineHistory.length - i) * ptW;
            const pqs = timelineHistory[i].pqs;
            const y = h - pqs * h;
            ctx.lineTo(x, y);
        }
        ctx.lineTo(w, h);
        ctx.fill();
        ctx.globalAlpha = 1.0;
        
        // Draw Labels
        ctx.fillStyle = 'rgba(255, 255, 255, 0.7)';
        ctx.font = '10px Inter';
        ctx.textAlign = 'right';
        ctx.fillText(`Target: ${lastTarget.toFixed(1)}ms`, w - 10, targetY - 5);
        const lastPqs = timelineHistory[timelineHistory.length - 1].pqs;
        ctx.fillStyle = colors.secondary;
        ctx.fillText(`PQS: ${(lastPqs*100).toFixed(0)}%`, w - 10, h - lastPqs*h - 5);
        return;
    }

    if (vizMode === 'vectorscope') {
        const cx = w / 2;
        const cy = h / 2;
        const radius = Math.min(cx, cy) * 0.85;

        // Draw Lissajous polar grid lines
        ctx.strokeStyle = 'rgba(255, 255, 255, 0.08)';
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.arc(cx, cy, radius, 0, Math.PI * 2);
        ctx.arc(cx, cy, radius * 0.5, 0, Math.PI * 2);
        ctx.moveTo(cx - radius, cy); ctx.lineTo(cx + radius, cy);
        ctx.moveTo(cx, cy - radius); ctx.lineTo(cx, cy + radius);
        ctx.moveTo(cx - radius * 0.707, cy - radius * 0.707); ctx.lineTo(cx + radius * 0.707, cy + radius * 0.707);
        ctx.moveTo(cx - radius * 0.707, cy + radius * 0.707); ctx.lineTo(cx + radius * 0.707, cy - radius * 0.707);
        ctx.stroke();

        // Draw labels (+M Mid/Mono Top, -M Bottom, +S Side Left/Right)
        ctx.fillStyle = 'rgba(255, 255, 255, 0.35)';
        ctx.font = '11px Outfit, Inter, sans-serif';
        ctx.textAlign = 'center';
        ctx.fillText('+M (Mono)', cx, cy - radius - 6);
        ctx.fillText('+S (Wide)', cx + radius + 24, cy + 4);

        // Draw Lissajous X-Y Phase Correlation Trace
        ctx.strokeStyle = colors.primary;
        ctx.lineWidth = 1.5;
        ctx.globalAlpha = 0.85;
        ctx.beginPath();
        const pts = Math.min(timeDataL.length, timeDataR.length, 512);
        for (let i = 0; i < pts; i++) {
            const lVal = timeDataL[i] || timeData[i] || 0;
            const rVal = timeDataR[i] || timeData[i] || 0;
            // Mid = (L + R) * 0.707 (Vertical Axis Y, up is negative Y in canvas)
            // Side = (L - R) * 0.707 (Horizontal Axis X)
            const mid = (lVal + rVal) * 0.707;
            const side = (lVal - rVal) * 0.707;
            const px = cx + side * radius;
            const py = cy - mid * radius;
            if (i === 0) ctx.moveTo(px, py);
            else ctx.lineTo(px, py);
        }
        ctx.stroke();
        ctx.globalAlpha = 1.0;

        // Draw Phase Correlation Meter Bar bottom left (-1 to +1)
        const barW = 120, barH = 8, bx = 20, by = h - 25;
        ctx.fillStyle = 'rgba(255, 255, 255, 0.1)';
        ctx.fillRect(bx, by, barW, barH);
        const fillW = Math.max(0, Math.min(barW, ((phaseCorrelation + 1.0) * 0.5) * barW));
        ctx.fillStyle = phaseCorrelation < 0 ? '#ef4444' : (phaseCorrelation < 0.3 ? '#f59e0b' : colors.accent);
        ctx.fillRect(bx, by, fillW, barH);
        ctx.fillStyle = 'rgba(255, 255, 255, 0.7)';
        ctx.textAlign = 'left';
        ctx.fillText(`Phase: ${phaseCorrelation >= 0 ? '+' : ''}${phaseCorrelation.toFixed(2)}`, bx, by - 6);

        // Draw EBU R128 LUFS Readout bottom right
        ctx.textAlign = 'right';
        ctx.fillStyle = lufsIntegrated > -14 ? '#f59e0b' : colors.secondary;
        ctx.fillText(`LUFS: ${lufsIntegrated.toFixed(1)} dB`, w - 20, h - 18);
        return;
    }

    // Draw glowing FFT spectrum bars
    const barWidth = (w / freqData.length) * 1.8;
    let x = 0;
    for (let i = 0; i < freqData.length; i++) {
        const val = freqData[i] / 255.0;
        const barHeight = val * (h * 0.75);
        if (barHeight > 2) {
            ctx.fillStyle = colors.primary;
            ctx.globalAlpha = 0.3 + val * 0.5;
            ctx.fillRect(x, h - barHeight, barWidth - 1, barHeight);
        }
        x += barWidth;
        if (x > w) break;
    }
    ctx.globalAlpha = 1.0;

    // Draw oscilloscope time waveform
    ctx.strokeStyle = colors.accent;
    ctx.lineWidth = 2;
    ctx.beginPath();
    const sliceWidth = w / timeData.length;
    let tx = 0;
    for (let i = 0; i < timeData.length; i++) {
        const v = timeData[i];
        const ty = (h / 2) + v * (h * 0.45);
        if (i === 0) ctx.moveTo(tx, ty);
        else ctx.lineTo(tx, ty);
        tx += sliceWidth;
    }
    ctx.stroke();

    // Subtle center reference line
    ctx.strokeStyle = 'rgba(255,255,255,0.06)';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, h / 2);
    ctx.lineTo(w, h / 2);
    ctx.stroke();
}
