const fs = require('fs');
let html = fs.readFileSync('src/broadcaster.html', 'utf8').replace(/\r\n/g, '\n');

const target = `                <!-- Presets -->
                <div>
                    <div class="sb-section-label">Configuration Presets</div>
                    <p>Web Audio natively processes in 32-bit float end-to-end. 32-Bit Float mode delivers exact
                        bit-perfect precision with zero conversion loss. Echo cancellation, noise suppression &amp; AGC
                        are bypassed.</p>
                </div>`;

const replacement = `                <!-- Presets -->
                <div>
                    <div class="sb-section-label">Configuration Presets</div>
                    <div class="sb-presets">
                        <div class="sb-preset-card active" onclick="applyPreset('float32','native',this)">
                            <div class="sb-preset-tier"> Native Bit-Perfect</div>
                            <div class="sb-preset-name">32-Bit Float (Zero Quantization Loss)</div>
                        </div>
                        <div class="sb-preset-card" onclick="applyPreset('float64','auto-max',this)">
                            <div class="sb-preset-tier"> Double Precision Container</div>
                            <div class="sb-preset-name">64-Bit Float (Oversampled / 2x Bandwidth)</div>
                        </div>
                        <div class="sb-preset-card" onclick="applyPreset('int24','192000',this)">
                            <div class="sb-preset-tier"> Studio Master</div>
                            <div class="sb-preset-name">24-Bit Studio PCM</div>
                        </div>
                        <div class="sb-preset-card" onclick="applyPreset('int16','48000',this)">
                            <div class="sb-preset-tier"> Lowest Latency</div>
                            <div class="sb-preset-name">16-Bit Fast Broadcast</div>
                        </div>
                    </div>
                </div>

                <!-- Source -->
                <div>
                    <div class="sb-section-label">Capture Settings</div>
                    <div class="form-group">
                        <label class="form-label" for="sourceType">Source Mode</label>
                        <select id="sourceType" class="sb-select">
                            <option value="display"> System / Tab Audio</option>
                            <option value="mic"> Audio Device / Virtual Cable</option>
                        </select>
                    </div>
                    <div id="audioDeviceGroup" class="form-group" style="display:none;">
                        <label class="form-label" for="audioDeviceSelect">Input Device</label>
                        <select id="audioDeviceSelect" class="sb-select">
                            <option value="default">System Default Input</option>
                        </select>
                    </div>
                    <div class="form-group" style="margin-top:0.8rem;" id="nativeDesktopBypassGroup">
                        <div style="background:rgba(245, 158, 11, 0.08); border:1px solid rgba(245, 158, 11, 0.25); border-radius:10px; padding:0.75rem;">
                            <div style="display:flex; align-items:center; justify-content:space-between; margin-bottom:0.35rem;">
                                <label class="form-label" for="nativeDesktopBypass" style="margin-bottom:0; font-weight:700; color:#fbbf24; cursor:pointer; display:flex; align-items:center; gap:0.4rem;">
                                    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5"><polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"></polygon></svg>
                                    Hardware WASAPI Direct Mode
                                </label>
                                <input type="checkbox" id="nativeDesktopBypass" style="width:1.15rem; height:1.15rem; accent-color:#f59e0b; cursor:pointer;" checked onchange="updateBypassHelperText(this.checked)">
                            </div>
                            <div id="bypassHelperText" style="font-size:0.7rem; color:var(--text2); line-height:1.45;">
                                <strong>Active:</strong> Direct UDP Multicast to Desktop &amp; Native Android Receiver. <em>(Uncheck to stream to mobile web browsers).</em>
                            </div>
                        </div>
                    </div>
                    <details class="advanced-settings-accordion"
                        style="margin-top:0.8rem; background:rgba(255,255,255,0.02); border:1px solid var(--border); border-radius:8px; padding:0.6rem 0.8rem;">
                        <summary
                            style="cursor:pointer; font-size:0.78rem; font-weight:700; color:var(--text2); user-select:none;">
                            Advanced Format &amp; Clock Overrides</summary>
                        <div style="margin-top:0.7rem;">
                            <div class="form-group">
                                <label class="form-label" for="audioFormat">Bit-Depth / Format</label>
                                <select id="audioFormat" class="sb-select">
                                    <option value="float32" selected> 32-Bit Float (Native Bit-Perfect &amp; Zero Loss)</option>
                                    <option value="float64"> 64-Bit Float (Oversampled / 2x Bandwidth)</option>
                                    <option value="int24"> 24-Bit Studio PCM</option>
                                    <option value="int16"> 16-Bit PCM</option>
                                </select>
                            </div>
                            <div class="form-group">
                                <label class="form-label" for="sampleRateMode">Sample Rate Clock</label>
                                <select id="sampleRateMode" class="sb-select">
                                    <option value="auto-max"> Auto-Max (up to 768kHz)</option>
                                    <option value="native" selected> Auto-Match OS Rate</option>
                                    <option value="esports"> Esports Ultra-Fast (2.5ms Batching)</option>
                                    <option value="768000"> 768,000 Hz</option>
                                    <option value="384000"> 384,000 Hz</option>
                                    <option value="192000"> 192,000 Hz</option>
                                    <option value="96000"> 96,000 Hz</option>
                                    <option value="48000"> 48,000 Hz</option>
                                    <option value="44100"> 44,100 Hz</option>
                                </select>
                            </div>
                        </div>
                    </details>
                    <div class="form-group" style="margin-top:0.8rem;">
                        <label class="form-label" for="customPinInput">Custom Room PIN (Optional 6 digits)</label>
                        <input id="customPinInput" type="text" class="sb-select"
                            placeholder="e.g. 123456 (Blank for Auto)" maxlength="6" pattern="\\d{6}">
                    </div>
                </div>

                <!-- Info -->
                <div class="sb-info">
                    <div class="sb-info-title"> Native 32-Bit Float Pipeline</div>
                    <p>Web Audio natively processes in 32-bit float end-to-end. 32-Bit Float mode delivers exact
                        bit-perfect precision with zero conversion loss. Echo cancellation, noise suppression &amp; AGC
                        are bypassed.</p>
                </div>`;

if (html.includes(target)) {
    html = html.replace(target, replacement);
    fs.writeFileSync('src/broadcaster.html', html, 'utf8');
    console.log('Successfully patched broadcaster.html');
} else {
    console.error('Target not found in broadcaster.html');
}
