// @ts-nocheck
// Dedicated Web Worker for OffscreenCanvas Visualizer & FFT Rendering (Phase 1 / Q3 2026)
// Isolates heavy 2D/WebGL canvas operations from the audio processing and UI main threads.

// Phase 1 (Q3 2026): uncomment when files are created
// const wgpuUrl = './webgpu-waterfall.js';
// const wglUrl = './webgl-waterfall.js';
// try { import(/* @vite-ignore */ wgpuUrl).catch(()=>{}); } catch(e) {}
// try { import(/* @vite-ignore */ wglUrl).catch(()=>{}); } catch(e) {}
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
let timelineHistory = new Array(300);
let timelineCount = 0;
let timelineHead = 0;
const MAX_TIMELINE_POINTS = 300;
let animId = null;

// FIX(M5): requestAnimationFrame is only available in OffscreenCanvas dedicated workers
// (Chrome 69+). In a classic worker context it is undefined, causing a ReferenceError that
// silently kills the visualizer loop. Provide a fallback using setTimeout at ~60fps.
const _raf = typeof requestAnimationFrame === 'function'
    ? (cb) => requestAnimationFrame(cb)
    : (cb) => setTimeout(cb, 16);
const _caf = typeof cancelAnimationFrame === 'function'
    ? (id) => cancelAnimationFrame(id)
    : (id) => clearTimeout(id);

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
            timelineHistory[timelineHead] = {
                bufferMs: data.bufferMs,
                targetMs: data.targetMs || data.bufferMs,
                pqs: typeof data.pqs !== 'undefined' ? data.pqs : 1.0,
                tier: data.tier || 1
            };
            timelineHead = (timelineHead + 1) % MAX_TIMELINE_POINTS;
            if (timelineCount < MAX_TIMELINE_POINTS) timelineCount++;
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
        case 'cyberpunk': return { primary: '#f43f5e', secondary: '#ec4899', accent: '#fb7185', glow: 'rgba(244, 63, 94, 0.4)' };
        case 'synthwave': return { primary: '#d946ef', secondary: '#06b6d4', accent: '#f97316', glow: 'rgba(217, 70, 239, 0.4)' };
        case 'obsidian': return { primary: '#10b981', secondary: '#059669', accent: '#34d399', glow: 'rgba(16, 185, 129, 0.4)' };
        case 'solar': return { primary: '#f59e0b', secondary: '#ef4444', accent: '#fbbf24', glow: 'rgba(245, 158, 11, 0.4)' };
        case 'matrix': return { primary: '#22c55e', secondary: '#15803d', accent: '#4ade80', glow: 'rgba(34, 197, 94, 0.4)' };
        default: return { primary: '#06b6d4', secondary: '#3b82f6', accent: '#22d3ee', glow: 'rgba(6, 182, 212, 0.4)' }; // aurora
    }
}

// 3D Audio Nebula Particle Engine State
let particlePool = [];
const NUM_PARTICLES = 90;

function initParticles(w, h) {
    particlePool = [];
    for (let i = 0; i < NUM_PARTICLES; i++) {
        particlePool.push({
            x: (Math.random() - 0.5) * w,
            y: (Math.random() - 0.5) * h,
            z: Math.random() * 400 + 50,
            baseRadius: Math.random() * 3 + 1.5,
            angle: Math.random() * Math.PI * 2,
            speed: Math.random() * 0.02 + 0.005,
            bandIdx: Math.floor(Math.random() * 128)
        });
    }
}

function renderFrame() {
    if (!ctx) return;
    const w = canvasWidth;
    const h = canvasHeight;

    // Background clear with subtle gradient fade
    ctx.fillStyle = theme === 'light' ? '#f8fafc' : '#070a12';
    ctx.fillRect(0, 0, w, h);

    if (!isPlaying) {
        // Draw idle center line
        ctx.strokeStyle = 'rgba(255,255,255,0.08)';
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.moveTo(0, h / 2);
        ctx.lineTo(w, h / 2);
        ctx.stroke();
        return;
    }

    const colors = getComboColors(combo);

    // Energy calculation across 3 bands
    let bassEnergy = 0, midEnergy = 0, trebleEnergy = 0;
    if (freqData && freqData.length > 0) {
        for (let i = 0; i < 16; i++) bassEnergy += freqData[i];
        bassEnergy /= (16 * 255);
        for (let i = 16; i < 96; i++) midEnergy += freqData[i];
        midEnergy /= (80 * 255);
        for (let i = 96; i < 256; i++) trebleEnergy += freqData[i];
        trebleEnergy /= (160 * 255);
    }

    if (vizMode === 'particles') {
        if (particlePool.length === 0) initParticles(w, h);

        const cx = w / 2;
        const cy = h / 2;

        // Ambient bass glow halo
        const haloRadius = Math.min(w, h) * (0.2 + bassEnergy * 0.35);
        const grad = ctx.createRadialGradient(cx, cy, 10, cx, cy, haloRadius * 1.5);
        grad.addColorStop(0, colors.glow);
        grad.addColorStop(1, 'rgba(0,0,0,0)');
        ctx.fillStyle = grad;
        ctx.beginPath();
        ctx.arc(cx, cy, haloRadius * 1.5, 0, Math.PI * 2);
        ctx.fill();

        // Render 3D Nebula Particles
        const fov = 300;
        ctx.lineWidth = 1;

        for (let i = 0; i < particlePool.length; i++) {
            const p = particlePool[i];
            p.angle += p.speed * (1.0 + midEnergy * 2.0);
            p.z -= (1.0 + bassEnergy * 5.0);
            if (p.z < 10) p.z += 450;

            const audioVal = (freqData[p.bandIdx] || 0) / 255.0;
            const scale = fov / p.z;
            const px = cx + (p.x * Math.cos(p.angle) - p.y * Math.sin(p.angle)) * scale;
            const py = cy + (p.x * Math.sin(p.angle) + p.y * Math.cos(p.angle)) * scale;
            const r = p.baseRadius * scale * (1.0 + audioVal * 2.5);

            if (px < 0 || px > w || py < 0 || py > h) continue;

            ctx.fillStyle = audioVal > 0.6 ? colors.accent : (p.bandIdx % 2 === 0 ? colors.primary : colors.secondary);
            ctx.globalAlpha = Math.min(1.0, (1.0 - p.z / 500.0) * (0.4 + audioVal * 0.6));
            ctx.beginPath();
            ctx.arc(px, py, r, 0, Math.PI * 2);
            ctx.fill();

            if (audioVal > 0.4 && trebleEnergy > 0.15) {
                for (let j = i + 1; j < Math.min(i + 8, particlePool.length); j++) {
                    const p2 = particlePool[j];
                    const scale2 = fov / p2.z;
                    const px2 = cx + (p2.x * Math.cos(p2.angle) - p2.y * Math.sin(p2.angle)) * scale2;
                    const py2 = cy + (p2.x * Math.sin(p2.angle) + p2.y * Math.cos(p2.angle)) * scale2;
                    const distSq = (px - px2) ** 2 + (py - py2) ** 2;

                    if (distSq < (90 * scale) ** 2) {
                        ctx.strokeStyle = colors.accent;
                        ctx.globalAlpha = 0.3 * (1.0 - Math.sqrt(distSq) / (90 * scale));
                        ctx.beginPath();
                        ctx.moveTo(px, py);
                        ctx.lineTo(px2, py2);
                        ctx.stroke();
                    }
                }
            }
        }
        ctx.globalAlpha = 1.0;

        ctx.strokeStyle = colors.primary;
        ctx.lineWidth = 2 + bassEnergy * 4;
        ctx.beginPath();
        ctx.arc(cx, cy, Math.min(w, h) * 0.18 * (1.0 + bassEnergy * 0.25), 0, Math.PI * 2);
        ctx.stroke();

    } else if (vizMode === 'waterfall') {
        if (useWebGPU && webGpu) {
            webGpu.pushData(freqData);
            webGpu.render(colors);
            return;
        } else if (useWebGL && webGl) {
            webGl.pushData(freqData);
            webGl.render(colors);
            return;
        }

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
                ctx.fillStyle = val > 0.7 ? colors.primary : (val > 0.35 ? colors.accent : colors.secondary);
                ctx.globalAlpha = Math.min(1.0, val * 1.3) * (1.0 - (r / MAX_WATERFALL_ROWS) * 0.6);
                ctx.fillRect(c * colWidth, y, colWidth + 1, rowHeight + 1);
            }
        }
        ctx.globalAlpha = 1.0;
    } else if (vizMode === 'timeline') {
        if (timelineCount >= 2) {
            const ptW = w / MAX_TIMELINE_POINTS;
            let maxBuffer = 50;
            for (let i = 0; i < timelineCount; i++) {
                const item = timelineCount < MAX_TIMELINE_POINTS ? timelineHistory[i] : timelineHistory[(timelineHead + i) % MAX_TIMELINE_POINTS];
                if (item && item.bufferMs * 1.5 > maxBuffer) maxBuffer = item.bufferMs * 1.5;
            }
            
            const lastIdx = timelineCount < MAX_TIMELINE_POINTS ? timelineCount - 1 : (timelineHead - 1 + MAX_TIMELINE_POINTS) % MAX_TIMELINE_POINTS;
            const lastItem = timelineHistory[lastIdx];
            const lastTarget = lastItem ? lastItem.targetMs : 20;

            ctx.strokeStyle = 'rgba(255, 255, 255, 0.2)';
            ctx.setLineDash([5, 5]);
            ctx.beginPath();
            const targetY = h - (lastTarget / maxBuffer) * h;
            ctx.moveTo(0, targetY);
            ctx.lineTo(w, targetY);
            ctx.stroke();
            ctx.setLineDash([]);
            
            ctx.strokeStyle = colors.primary;
            ctx.lineWidth = 2;
            ctx.beginPath();
            for (let i = 0; i < timelineCount; i++) {
                const item = timelineCount < MAX_TIMELINE_POINTS ? timelineHistory[i] : timelineHistory[(timelineHead + i) % MAX_TIMELINE_POINTS];
                const x = w - (timelineCount - i) * ptW;
                const y = h - ((item ? item.bufferMs : 0) / maxBuffer) * h;
                if (i === 0) ctx.moveTo(x, y);
                else ctx.lineTo(x, y);
            }
            ctx.stroke();
            
            ctx.fillStyle = colors.secondary;
            ctx.globalAlpha = 0.2;
            ctx.beginPath();
            ctx.moveTo(w - timelineCount * ptW, h);
            for (let i = 0; i < timelineCount; i++) {
                const item = timelineCount < MAX_TIMELINE_POINTS ? timelineHistory[i] : timelineHistory[(timelineHead + i) % MAX_TIMELINE_POINTS];
                const x = w - (timelineCount - i) * ptW;
                const pqs = item ? item.pqs : 1.0;
                const y = h - pqs * h;
                ctx.lineTo(x, y);
            }
            ctx.lineTo(w, h);
            ctx.fill();
            ctx.globalAlpha = 1.0;
            
            ctx.fillStyle = 'rgba(255, 255, 255, 0.7)';
            ctx.font = '10px Inter';
            ctx.textAlign = 'right';
            ctx.fillText(`Target: ${lastTarget.toFixed(1)}ms`, w - 10, targetY - 5);
            const lastPqs = lastItem ? lastItem.pqs : 1.0;
            ctx.fillStyle = colors.secondary;
            ctx.fillText(`PQS: ${(lastPqs*100).toFixed(0)}%`, w - 10, h - lastPqs*h - 5);
        }
    } else if (vizMode === 'vectorscope') {
        const cx = w / 2;
        const cy = h / 2;
        const radius = Math.min(cx, cy) * 0.85;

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

        ctx.fillStyle = 'rgba(255, 255, 255, 0.35)';
        ctx.font = '11px Outfit, Inter, sans-serif';
        ctx.textAlign = 'center';
        ctx.fillText('+M (Mono)', cx, cy - radius - 6);
        ctx.fillText('+S (Wide)', cx + radius + 24, cy + 4);

        ctx.strokeStyle = colors.primary;
        ctx.lineWidth = 1.5;
        ctx.globalAlpha = 0.85;
        ctx.beginPath();
        const pts = Math.min(timeDataL.length, timeDataR.length, 512);
        for (let i = 0; i < pts; i++) {
            const lVal = timeDataL[i] || timeData[i] || 0;
            const rVal = timeDataR[i] || timeData[i] || 0;
            const mid = (lVal + rVal) * 0.707;
            const side = (lVal - rVal) * 0.707;
            const px = cx + side * radius;
            const py = cy - mid * radius;
            if (i === 0) ctx.moveTo(px, py);
            else ctx.lineTo(px, py);
        }
        ctx.stroke();
        ctx.globalAlpha = 1.0;

        const barW = 120, barH = 8, bx = 20, by = h - 25;
        ctx.fillStyle = 'rgba(255, 255, 255, 0.1)';
        ctx.fillRect(bx, by, barW, barH);
        const fillW = Math.max(0, Math.min(barW, ((phaseCorrelation + 1.0) * 0.5) * barW));
        ctx.fillStyle = phaseCorrelation < 0 ? '#ef4444' : (phaseCorrelation < 0.3 ? '#f59e0b' : colors.accent);
        ctx.fillRect(bx, by, fillW, barH);
        ctx.fillStyle = 'rgba(255, 255, 255, 0.7)';
        ctx.textAlign = 'left';
        ctx.fillText(`Phase: ${phaseCorrelation >= 0 ? '+' : ''}${phaseCorrelation.toFixed(2)}`, bx, by - 6);

        ctx.textAlign = 'right';
        ctx.fillStyle = lufsIntegrated > -14 ? '#f59e0b' : colors.secondary;
        ctx.fillText(`LUFS: ${lufsIntegrated.toFixed(1)} dB`, w - 20, h - 18);
    } else {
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

        ctx.strokeStyle = 'rgba(255,255,255,0.06)';
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.moveTo(0, h / 2);
        ctx.lineTo(w, h / 2);
        ctx.stroke();
    }

    // Top-Left Audio Telemetry HUD Stamp
    ctx.fillStyle = 'rgba(255, 255, 255, 0.45)';
    ctx.font = '10px "JetBrains Mono", monospace';
    ctx.textAlign = 'left';
    const modeBadge = vizMode.toUpperCase();
    const lufsVal = lufsIntegrated.toFixed(1);
    ctx.fillText(`[${modeBadge}] LUFS: ${lufsVal} dB | BASS: ${Math.round(bassEnergy*100)}% | MIDS: ${Math.round(midEnergy*100)}% | TREB: ${Math.round(trebleEnergy*100)}%`, 12, 18);
}

