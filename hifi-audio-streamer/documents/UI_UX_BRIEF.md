# UI/UX Design Brief & Ergonomics Specification ([UI_UX_BRIEF.md](file:///d:/Audio/hifi-audio-streamer/documents/UI_UX_BRIEF.md))
## HiFi Audiophile & Esports Real-Time Audio Streamer

**Document Version:** 9.0.0  
**Status:** Production Ready (Studio & Native Edition)

---

## 1. Core Design Vision & Aesthetics

The UI for both the Web Console (`broadcaster.html`, `receiver.html`) and Native Applications (Tauri Desktop, Android Jetpack Compose) adheres to a **Dark Studio Glassmorphism** design language:

- **Surface Tokens:** Deep obsidian backgrounds (`#0a0b0e`), elevated frosted glass cards (`rgba(255, 255, 255, 0.04)`), and 1px crisp borders (`rgba(255, 255, 255, 0.08)`).
- **Vibrant Accent Palettes:**
  - **Neon Cyan (`#06b6d4`):** Real-time latency badges, active stream indicators.
  - **Emerald Green (`#10b981`):** Quartz phase lock, healthy network status.
  - **Amber Gold (`#f59e0b`):** Soft-knee limiter gain reduction, buffer warning.
  - **Crimson Coral (`#ef4444`):** Digital clipping alert, disconnected state.
  - **Violet Purple (`#8b5cf6`):** E2EE encryption active badge.

---

## 2. Platform Experiences

### 2.1 Web Broadcaster & Receiver (Zero UI Regressions)
- **Pixel-to-Pixel Guarantee:** The Rust WebAssembly migration (`wasm-broadcaster`) operates strictly under the hood. All HTML/CSS elements, real-time oscilloscope canvasses, and interactive sliders maintain 100% visual and interactive fidelity.
- **Audio Worklet Visualizer Throttling:** Desktop visualizers run smoothly at 30–60 FPS. On mobile devices, visualizer intervals throttle dynamically to 6.6 FPS when backgrounded, preserving battery life and eliminating thermal throttling.

### 2.2 Android Studio App (Jetpack Compose v9.0.0)
- **Rotating Vinyl Disc Animation:** Dynamic spinning vinyl disc reflecting stream playback state.
- **28-Bar Spectrum Analyzer:** Hardware-accurate FFT frequency visualization.
- **10-Band Graphic Equalizer:** Real-time cubic bezier curve visualization.
- **Stereo Phase Lissajous Scope:** Oscilloscope showing channel correlation.
- **Rolling Latency Chart:** 60-point cubic bezier latency telemetry graph.
