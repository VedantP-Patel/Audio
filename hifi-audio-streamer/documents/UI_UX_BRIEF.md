# UI/UX Design Brief & Ergonomics Specification ([UI_UX_BRIEF.md](file:///d:/Audio/hifi-audio-streamer/documents/UI_UX_BRIEF.md))
## HiFi Audiophile & Esports Real-Time Audio Streamer

**Design System Name:** Obsidian Cyber-Studio (`v8.0.0` The Rank 1 Edition)
**Design Philosophy:** Premium High-Fidelity Glassmorphism paired with High-Contrast Esports Functional Ergonomics — engineered for both audiophile precision and colorblind-safe, keyboard-accessible operation under real-time pressure.

---

## 1. Core Design Vision & Aesthetics

The interface is engineered to immediately evoke the precision of a multi-thousand-dollar hardware mastering console combined with the sleek, high-speed aesthetic of professional esports hardware.

### 1.1 Color Palette & Design Tokens
```css
:root {
    /* Surface */
    --bg-dark: #0a0b10;                  /* Deep Obsidian base */
    --panel-bg: rgba(18, 20, 28, 0.75);  /* Glassmorphic panel background */
    --panel-bg-solid: #12141c;           /* Fallback for backdrop-filter: none / reduced-transparency mode */
    --panel-border: rgba(255, 255, 255, 0.08);
    --panel-border-hover: rgba(255, 255, 255, 0.16);

    /* Interactive & status — each paired with an icon token, never color alone (see 1.3) */
    --cyan: #00f2fe;      /* Primary interactive highlight & real-time indicators */
    --blue-gradient: linear-gradient(135deg, #00f2fe 0%, #4facfe 100%);
    --purple: #8b5cf6;    /* Studio DSP / 3D Spatial accents */
    --emerald: #10b981;   /* Connected / Bit-perfect / Zero-drop status */
    --amber: #f59e0b;     /* Warning / High-jitter / Throttled state */
    --rose: #f43f5e;      /* Disconnected / Clip / Buffer Underrun alert */

    /* Text */
    --text-main: #f8fafc;
    --text-muted: #94a3b8;
    --text-disabled: #4b5563;

    /* Spacing scale (4px base unit) */
    --space-1: 4px;  --space-2: 8px;  --space-3: 12px;
    --space-4: 16px; --space-6: 24px; --space-8: 32px; --space-12: 48px;

    /* Radius scale */
    --radius-sm: 6px;  --radius-md: 10px;  --radius-lg: 16px;  --radius-pill: 999px;

    /* Elevation (glass panels stack — needs consistent depth) */
    --shadow-panel: 0 8px 32px rgba(0, 0, 0, 0.35);
    --shadow-raised: 0 12px 40px rgba(0, 0, 0, 0.5);
    --shadow-focus: 0 0 0 3px rgba(0, 242, 254, 0.45); /* keyboard focus ring, cyan */

    /* Motion */
    --ease-standard: cubic-bezier(0.4, 0, 0.2, 1);
    --duration-fast: 120ms;
    --duration-base: 220ms;
}
```

> **Contrast check:** `--text-muted (#94a3b8)` on `--bg-dark (#0a0b10)` passes WCAG AA for normal text (~6.3:1). `--amber` and `--rose` on `--panel-bg` should be spot-checked at final opacity — glassmorphic panels sitting over bright source video (e.g. game capture) can drop effective contrast below 4.5:1. Add `--panel-bg-solid` as an automatic fallback when `prefers-reduced-transparency: reduce` is set.

### 1.2 Typography
- **Primary Interface Font:** `Outfit`, `Inter`, `system-ui`, `-apple-system`, `sans-serif`.
- **Technical & Metric Font:** `'JetBrains Mono'`, `Consolas`, `monospace` — used for real-time sample rates, buffer depth (ms), clock drift (PPM), and room PIN codes.
- **Type scale:** `12px` (metric micro-labels) / `14px` (body, muted) / `16px` (body, main) / `20px` (section headers) / `28px` (hero metrics, e.g. active latency readout). Minimum interactive text size: `14px`.

### 1.3 Status Communication (Colorblind-Safe)
Color alone must never be the only signal for status. Every status color pairs with a shape/icon so the ~8% of users with red-green color vision deficiency can distinguish `amber` (warning) from `rose` (critical) at a glance:

| Color | Meaning | Paired Icon |
|---|---|---|
| `--emerald` | Connected / Bit-perfect / Zero-drop | ✓ filled circle |
| `--amber` | Warning / High-jitter / Throttled | ▲ triangle |
| `--rose` | Disconnected / Clip / Buffer Underrun | ✕ octagon |
| `--cyan` | Active / Real-time / Live | ● pulsing dot |

---

## 2. Layout Architecture & Screen Responsiveness

### 2.1 Breakpoints
| Name | Range | Layout behavior |
|---|---|---|
| `mobile` | `< 640px` | Single column, bottom-anchored transport controls, thumb-zone priority |
| `tablet` | `640px – 1024px` | Two-column, DSP suite collapses into an accordion |
| `desktop` | `> 1024px` | Full multi-column console layout |
| `ultrawide` | `> 1920px` | Max content width capped at `1600px`, centered, to prevent VU meters/listener cards from stretching past a comfortable scan width |

### 2.2 Broadcaster Studio Console ([broadcaster.html](file:///d:/Audio/hifi-audio-streamer/public/broadcaster.html))
- **Desktop Focus:** Multi-column layout separating **Audio Source Selection**, **Format & Sample Rate Matrix**, **Real-Time Network Interface Monitor**, and **Connected Listeners Management**.
- **Visual Affordances:**
  - Large interactive **QR Code Card** with one-click URL copying and quick-launch links (`?room=XXXXX`). On copy, show a `2s` toast confirmation (visual **and** `aria-live="polite"` announcement for screen readers).
  - **Live VU Meters:** Instant visual validation of input gain, clipping, and Left/Right channel balance. Clip indicator uses `--rose` + octagon icon and persists (doesn't auto-clear) until manually acknowledged, since a missed clip is a real recording defect.
  - **Kick/Manage Action:** Individual viewer cards displaying connection type (`Wi-Fi`, `LAN`, `USB Tethering`) with instant disconnect controls. Disconnect is a two-step confirm (button → "Confirm kick?") to prevent misclicks during fast broadcasting.
- **Empty state:** Before any listener connects, show the QR/room code prominently with a muted "Waiting for listeners…" message rather than a blank panel.
- **Error state:** If the audio input device disconnects mid-broadcast, the source panel switches to `--rose` border + octagon icon and surfaces a one-click "Reselect Device" action — never fail silently.

### 2.3 Receiver Handheld Interface ([receiver.html](file:///d:/Audio/hifi-audio-streamer/public/receiver.html))
- **Mobile-First Ergonomics:** Designed for single-handed thumb navigation on smartphones (`iPhone`, `Android`) while functioning seamlessly on desktop monitors. All primary controls sit within the bottom 60% of viewport height on mobile (thumb reach zone).
- **Top-Level Status Header:** Compact status bar displaying active Profile (`INSTANT [1MS]`, `ESPORTS [3.5MS]`, `STUDIO [5MS]`), estimated physical latency, and current network transport (`WebRTC P2P` vs `TCP Relay`).
- **Reconnection UX:** On dropped connection, show a non-blocking `--amber` banner with automatic retry countdown, rather than kicking the user back to a room-code entry screen. Escalates to `--rose` only after retries are exhausted.

---

## 3. Interactive Controls & Ergonomic Feedback

### 3.1 Unlocked AUDIO BUFFER Slider (`1 ms – 256 ms`)
- **Behavior:** Smooth range slider with instant visual readout (`#audioBufferText`). Fully keyboard-operable: `Arrow Left/Right` = ±1ms, `Shift+Arrow` = ±10ms, `Home/End` = min/max. Focus state uses `--shadow-focus`.
- **Snapping & Profile Mapping** (covers the full 1–256ms range with no gaps):
  - `1 ms – 2 ms` → cyan tag: **`INSTANT PASS-THROUGH`** (`0.5ms` packet interval).
  - `3 ms – 4 ms` → green tag: **`ESPORTS ULTRA-LOW`** (`1.0ms` packet interval).
  - `5 ms – 100 ms` → blue tag: **`STUDIO MASTER / NATIVE`** (`1.25ms` packet interval; default `5ms` maps exactly here).
  - `101 ms – 179 ms` → yellow tag: **`MAX BUFFER / STABILITY`**.
  - `180 ms – 256 ms` → purple tag: **`BLUETOOTH / WIRELESS SYNC`**.
  - **Boundary crossing:** Tag/color transitions animate over `--duration-fast` (120ms) with no debounce — the profile label should feel instantaneous since it reflects actual packet behavior the moment the value changes, not a UI-only delay.
  - **Live readout:** `aria-live="polite"` region announces the new profile name (not the raw ms value on every pixel of drag) so screen reader users aren't flooded during a drag gesture.

### 3.2 Studio Master DSP Suite Controls
- **Preset Quick-Action Buttons:** 4 buttons with a glowing active border (visual) **and** an `aria-pressed` state (assistive tech) — "tactile" in the original spec should be read as *visually tactile*; if physical haptic feedback (mobile vibration API) is intended for touch devices, call that out explicitly as a separate requirement.
  1. **FLAT (Bit-Perfect):** Sets all EQ bands to `0 dB`, crossfeed to `0%`, disables subsonic filter, badge turns `--emerald` + ✓ icon (`FLAT (BIT-PERFECT)`).
  2. **3D Immersive:** Engages Bauer DSP Crossfeed (`40%`) and wide spatial EQ for cinematic headphone listening.
  3. **Deep Bass & Punch:** Boosts `60 Hz` low-shelf by `+6.0 dB` with subtle `10%` crossfeed for punchy bass without muddiness.
  4. **Vocal Clarity:** Peaking boost at `2.5 kHz` (`+4.5 dB`) for dialogue and lyrical monitoring.
- **Preset conflict handling:** Manually adjusting any parametric slider after selecting a preset should visually "unselect" the preset button (remove active glow) — the UI must never show a preset as active while its actual values have drifted from that preset's definition.
- **Parametric Sliders:** Individual sliders for `Punch`, `Body`, `Vocal`, `Air`, `Crossfeed (%)`, and a `Subsonic Protection` checkbox (`20Hz`). Each slider shows its numeric value in the monospace metric font, editable via direct keyboard input (not drag-only) for precision use cases.

### 3.3 v4.0.0 Studio Acoustic Calibration & Diagnostic Ergonomics
- **Sonar Room Calibration Modal (`btnCalibrateRoom` & Modal):** Dedicated action button inside the Studio Master card triggering a 2.5-second logarithmic chirp frequency sweep. Guides the user through positioning their mobile or desktop microphone at ear level, visualizes the real-time frequency response curve during measurement, and displays computed peak/notch biquad frequencies upon completion.
- **EBU R128 Loudness Badge (`chipLufs`):** Real-time integrated and short-term loudness display in `LUFS` (-23 LUFS broadcast reference target). Shifts color based on target proximity (`--emerald` optimal, `--amber` loud, `--rose` clipping).
- **Stereo Phase Correlation Badge (`chipPhase`):** Displays real-time phase correlation coefficient ($+1.00$ mono compatible, $0.00$ uncorrelated, $-1.00$ out-of-phase cancellation warning).
- **3-Mode Visualizer Selector (`btnModeSpectrum`, `btnModeWaterfall`, `btnModeVectorscope`):** Pill-style mode group allowing instant switching between:
  - **Spectrum (`bars`):** High-speed 60FPS dual-channel FFT bar chart.
  - **Waterfall (`waterfall`):** 2D/3D rolling spectrogram decay history (`75 rows`).
  - **Vectorscope (`vectorscope`):** X-Y Lissajous phase correlation polar grid displaying stereo width and diagonal phase rotation.
- **Worklet CPU Budget Headroom Badge (`chipCpuBudget`):** Displays real-time DSP execution duration vs the physical block budget (e.g. `24% (0.64ms)` for a 2.67ms block).
- **True-Peak (ISP) Meter (`chipTruePeak`):** 4x oversampling inter-sample peak readout in `dBTP`. Shifting to high-contrast `--rose` (`#ef4444`) when lookahead limiter engages.

---

## 4. Mobile & Thermal UX Protections

When viewed on mobile devices (`isMobile = true`), the UI automatically transitions to **Battery Saver & Thermal Safe Mode**:
1. **Visualizer Framerate Throttling:** The oscilloscope canvas (`#visualizer`) drops from `30 FPS` down to **`6.6 FPS` (`150 ms` interval)**, reducing GPU load and heat buildup during extended handheld sessions.
2. **Single-Trace Rendering:** Switches from dual stereo lines to a single consolidated waveform trace (`analyser.fftSize = 1024`), cutting CPU rendering loops by ~50%.
3. **Status Polling Throttling:** Network/latency metric polling drops from `1s` to `3s` intervals in thermal-safe mode — this was previously unaddressed and is an equal contributor to battery drain alongside the visualizer.
4. **Page Visibility Auto-Pause:** If the user turns off their phone screen or locks the device while listening, the visualizer drawing loop (`cancelAnimationFrame` / `clearTimeout`) instantly pauses while background audio playback continues uninterrupted at full fidelity. Audio decoding/network threads are explicitly exempted from throttling — only rendering and non-critical polling are affected.
5. **Reduced Motion:** All non-essential animations (tag transitions, glow pulses, toast entrances) respect `prefers-reduced-motion: reduce` and switch to instant state changes.

---

## 5. Open Items for Engineering Review
- Confirm actual contrast ratios for `--amber`/`--rose` at `0.75` panel opacity over worst-case bright backgrounds.
- Define the exact retry/backoff schedule for the receiver reconnection banner (Section 2.3).

---

## 6. v6.0.0 Telemetry & QoS Adaptation UI/UX

### 6.1 Real-Time Auto-QOS Badge & Pill Indicators
- **QoS Adaptation Pill:** When `PathCoordinator` triggers an automatic transition (`qos-adaptation` event), the broadcaster and receiver header pills pulse softly with state transitions:
  - **Tier 1 (Ultra-Lossless):** Emerald `#10b981` border with `AUTO-QOS (32-BIT FLOAT / 0% FEC)`.
  - **Tier 2 (Studio Protected):** Amber `#f59e0b` border with `AUTO-QOS (24-BIT PCM / 1:2 FEC)`.
  - **Tier 3 (Hybrid Safe Mode):** Rose `#f43f5e` border with `⚡ AUTO-QOS: STEPPED DOWN TO HYBRID`.

### 6.2 Zero-GC & Continuous ASRC Status Display
- **Slab Pool Indicator:** Shows `LINEAR SLAB POOL: ACTIVE (0 V8 GC PAUSES)` inside receiver diagnostics when `window._wasmPacketPool` is wired.
- **Continuous ASRC Drift Gauge:** Displays live PPM compensation offset (`e.g., PLL DRIFT: +14.2 PPM`) calculated directly by `AsrcPllEngine`.

---

## 7. v7.0.0 E2EE & Desktop System Tray Ergonomics

### 7.1 Per-Room E2EE Security Badge
- **`🔒 E2EE SECURED` UI Badge:** Displayed in the status bar of both [broadcaster.html](file:///d:/Audio/hifi-audio-streamer/public/broadcaster.html) and [receiver.html](file:///d:/Audio/hifi-audio-streamer/public/receiver.html) when the URL contains a valid 256-bit encryption key (`#key=...`). Emphasizes zero-knowledge payload privacy to the user.

### 7.2 Tauri v2 Desktop System Tray Ergonomics
- **System Tray Dock:** Provides one-click access to Open Receiver Studio, Open Broadcaster Monitor, Mute Toggle (`Ctrl+Alt+M`), DSP Preset Cycling (`Ctrl+Alt+P`), and Exit Studio.
- **Native Context Menus:** Uses OS-native tray menu rendering for crisp legibility and instant responsiveness.

---

## 8. v8.0.0 Native Thin-Client UX Ergonomics (The Rank 1 Update)

### 8.1 Native Hardware Bypass Dashboard
- **Hardware Takeover UI:** When `receiver.html` detects the native Tauri wrapper, it hides the standard WebRTC diagnostic panel (since WebRTC is bypassed) and replaces it with a **Native Hardware Active** badge, confirming to the user that the Rust daemon is in full control of the OS mixer.
- **ASIO / CoreAudio Status Indicators:** The latency meter shifts to display the true hardware buffer depth (e.g., `< 0.5ms ASIO`) instead of the web-based jitter buffer depth.
