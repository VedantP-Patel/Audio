# Latency baseline — Phase 0

Recorded 2026-08-29, after Phase 1, before Phase 2. Every later phase is measured
against this file, and every claim here says how it was obtained. Three tiers:

- **measured** — a number this repo produced on a run that can be repeated.
- **derived** — read off the code, arithmetically certain (a 240-sample frame at
  48 kHz *is* 5 ms), but never observed end to end.
- **estimated** — a documented figure for a component this project does not own
  (the WASAPI mixer period, Opus lookahead). Marked because they are the terms most
  likely to be wrong.

The point of the tiers is that the plan's headline "≈33–65 ms" was entirely
derived-and-estimated. This file is where that stops being true, one row at a time.

## The rig

`latency-probe`, three mechanisms:

| Command | Answers | Blind to |
|---|---|---|
| `gen` + `delay` | glass-to-ear, everything included | *where* the time went |
| `report` | per-stage budget from live stamps | anything outside the process |
| `bench` | what the audio callback costs on this CPU | anything that is not compute |

`selftest` gates the first two against synthetic paths with known answers, so a bad
field measurement can be blamed on the room rather than on the tool. It runs inside
`cargo test`.

```bash
cargo run --release -p latency-probe -- selftest
```

Verified this run: chirp correlation recovered an injected 23.500 ms as 23.500 ms
(error +0.000 ms, confidence 153.8×); the trace ring recovered an injected 30.990 ms
mean as p50 30.976 / p99 33.280 ms over 399 packets, 0 incomplete, 0 missing.

## What is instrumented

Eight stamp sites, `capture → encode → transmit → receive → decode → enqueue →
dequeue → render`. Sender-side three in `hifi-streamer-desktop`; receive-side five
across `hifi-core` (`packet.rs`, `dsp.rs`, `jitter.rs`) and
`native-receiver/rust-core`. Disarmed by default: each site is one relaxed atomic
load and no clock read until armed, which is why they ship rather than hide behind a
feature flag.

`hifi-core/tests/latency_trace.rs` drives a real packet through `build_rtp_packet →
parse_audio_packet → pop_stereo → Render` and asserts the leg values, the exact set
of stages that should be stamped, non-negativity of every measurable leg, and
`late_stamps() == 0`.

### The two-host join

The sender's stamps cannot cross the wire: the 32-byte header is fully packed and has
no version byte (plan item S3-5). So each side dumps its own half and `report` joins
them on the sequence number — the receiver's `capture` row is the header's `time_us`,
i.e. the same instant, so a repeated `capture` is ignored rather than re-opening the
slot and clearing the other half's stamps.

```bash
cargo run -p latency-probe -- report --stamps joined.csv --skew-us 0
```

- Desktop sender: `set_latency_trace_enabled(true)` → stream →
  `dump_latency_stamps(path)`.
- Android receiver: `AudioEngine.setLatencyTraceEnabled(true)` →
  `getLatencyReportTable()` / `getLatencyReportJson()`.

Snapshots are already skew-corrected, so replay with `--skew-us 0` or the correction
lands twice. `report` counts sequences whose two halves disagree about the capture
instant and says so — that is how a log pair from two different sessions is caught.

## Measured: audio-callback compute

```bash
cargo run --release -p latency-probe -- bench
```

x86-64 host, 256 frames at 48 kHz (5333 µs of audio per callback), 4000 callbacks
after a 64-callback warm-up:

| Configuration | mean | worst | per frame |
|---|---|---|---|
| all DSP stages neutral | 1.2 µs | 12 µs | 0.005 µs |
| EQ + spatializer engaged | 7.6 µs | 16 µs | 0.030 µs |
| + ASRC (PolyphaseSinc, ratio 1.0001) — the shipping callback | 25.2 µs | 119 µs | 0.098 µs |

**This falsifies part of plan item S1-2.** S1-2 predicted "3–8× lower receiver CPU …
which converts directly into headroom for a smaller Oboe buffer". The headroom does
not exist to be won: the full shipping callback is 0.5% of its period here, and even
scaling 5× for an A55 core it is ~2.4% mean and ~11% worst case. Compute is not what
sets the Oboe buffer floor. S1-2's real justification is the 119 µs worst case — a
23× spread over the mean, consistent with rubato's per-256-frame `take_data()`
allocation — and eliminating an audio-thread allocation is worth doing on its own
terms. It is not worth doing for the buffer size.

Not yet measured on ARM. The 3–5× scaling above is an estimate, and the allocation
spike is the term most likely to scale worse than linearly, because it depends on the
allocator rather than on the core.

## Measured: the receive chain on hardware

Device `35fbb9da` (2406ERN9CI, Android 16, Cortex-A55, arm64-v8a), phone and PC on one
/24 over Wi-Fi. ICMP RTT 3.0 ms both directions, so **one-way LAN ≈ 1.5 ms — measured**,
replacing the 1–3 ms estimate.

The sender here is `latency-probe send`, not the Tauri desktop app: it emits genuine
`build_rtp_packet` datagrams (32-byte header, `AudioFormat::Float32`, 128 frames =
2.667 ms, 375 packets/s) so every receive-side stage runs exactly as in production, but
it does **not** capture from WASAPI, does not encode, and — this is the important
omission — **does not run the clock-sync handshake**. Consequences below.

```bash
latency-probe send --to <phone-ip> --seconds 15
adb shell am start -n com.example.hifireceive/.MainActivity \
  -e TARGET_IP <pc-ip> -e TARGET_PIN 000000 --ez TRACE_LATENCY true
adb logcat -s HIFI_TRACE:I
```

Phone-local legs, so these are immune to the clock offset and are the trustworthy rows —
p50 over 2794 settled packets:

| Leg | p50 | p99 | max | Tier |
|---|---|---|---|---|
| `receive → decode` — **packet jitter buffer dwell** | 103.4 ms | 105.5 ms | 110.7 ms | measured |
| `decode → enqueue` | 0.001 ms | 0.001 ms | — | measured |
| `enqueue → dequeue` — audio ring dwell | 17.7 ms *quiet* → 91.1 ms *loaded* | 95.2 ms | 96.5 ms | measured |
| `dequeue → render` — DSP + output copy | 0.57 ms | 4.7 ms | **412 ms** | measured |

Also read off the live engine: **Oboe buffer 384 frames = 2 bursts × 192 = 8.00 ms**,
which lands inside the 5–10 ms derived row and promotes it to measured.

### The three findings this run produced

**1. The derived budget was missing its largest single term.** There is no row anywhere in
the table below for `receive → decode`, because the plan treated the packet jitter buffer
as part of "receiver jitter target". It is not: `PacketJitterBuffer::new(50, 1024)` sits
*before* the decoder and schedules playout with `target_playout_time_us`, so a packet
waits there **and then** waits again in the audio ring. Measured, those are 103 ms and
18–91 ms — two serialised buffers, not one.

The 103 ms is **not** the 50 ms `target_delay` behaving as designed. `insert` computes
`target_playout_time_us = ntp_time_us + clock_offset_us + target_delay` with no filter and no
clamp on the offset, so the ≈48 ms clock error this run carried (see "What this run cannot
say") lands in the deadline millisecond for millisecond: 50 nominal + 48 skew ≈ the 103
measured. That makes an unfiltered `clock_offset_us` a **latency** term, not just a
synchronisation-accuracy one.

**2. 29% of packets are discarded with zero network loss.** `/proc/net/snmp` before and
after a 10 s run: `InDatagrams` +3753 against 3750 sent, `RcvbufErrors` 0. The kernel got
everything. Yet the aggregator reports ~110 packets/s "missing from the sequence" —
they are dropped in userspace by `pop_next`'s too-late branch (`jitter.rs:164`), which
discards any packet whose playout time has fallen more than `drop_window_us` (50 ms)
behind. With a standing 103 ms queue that branch fires constantly, and dropping does not
shorten the queue, so it never stops firing. This is self-sustaining, and it is not the
S0-8 stall — S0-8's 64-slot scan cap is already fixed and the full-ring scan is in place.

It is also not an independent defect: it is a **consequence** of the inflation in finding 1.
The drop window is 50 ms and the skew-inflated dwell is ~103 ms, so every deadline is ~53 ms
in the past by the time it is examined. Fix the offset and the branch stops firing; fix the
branch alone and the queue stays 103 ms deep.

**3. A cold stream is silent for seconds.** A 2 s send produced **zero** received packets;
the identical 15 s send with a concurrent `ping` keeping the link warm produced 236
packets in its first second. Whatever the mechanism (radio power-save, ARP), the product
symptom is that pressing play drops the first several seconds of audio on the floor.

### What this run cannot say

`transmit → receive` is blank and `capture → render` is not usable. Differencing the
totals puts the receiver's clock **≈48 ms behind** the sender's, i.e. the skew estimate is
wrong by that much — expected, because `latency-probe send` never performs the NTP-style
exchange the real sender does. Two consequences:

- The cross-host legs stay **unmeasured**. They need the Tauri sender instrumented in the
  field, joined per the procedure below.
- The 91 ms audio-ring dwell is **partly an artifact**: `record_network_delay` derives
  `target_buffer_ms` from 3σ of *absolute* one-way delay, so a 48 ms skew inflates the
  target directly. That is plan item S0-1 reproducing itself under measurement rather than
  an independent defect — but it also means a real session's dwell is smaller than 91 ms,
  and the 17.7 ms figure from the quiet run is the better estimate of it.

## Derived: the structural budget

Unchanged from the plan except where Phase 1 moved it or the hardware run above replaced a
row. The rows still marked derived/estimated are what a field run with the real sender has
to confirm or refute.

| Stage | Before Phase 1 | Now | Tier | Source |
|---|---|---|---|---|
| WASAPI shared-mode loopback period | ~10 ms | ~10 ms | estimated | `BufferSize::Default` |
| Opus lookahead | ~6.5 ms | ~2.5 ms | estimated | S0-3 honoured `_is_low_latency` → `RestrictedLowdelay` |
| Opus frame | 5 ms | 5 ms | derived | 240 frames at 48 kHz |
| Network, LAN | 1–3 ms | **~1.5 ms** | measured | ICMP RTT 3.0 ms, this run |
| **Packet jitter buffer dwell** | *absent* | **103.4 ms** | measured | `receive → decode`, p50 over 2794 packets — 50 ms nominal + ≈48 ms unfiltered clock skew |
| Receiver jitter target (audio ring) | 5–30 ms | **17.7–91.1 ms** | measured | `enqueue → dequeue`, quiet → loaded |
| Decoder thread poll | 0–1 ms | 0–1 ms | derived | `sleep(1ms)`, S1-6 not started |
| Oboe buffer (burst × 2) | ~5–10 ms | **8.00 ms** | measured | 384 frames = 2 × 192, live engine |
| **Total** | **≈33–65 ms** | **≈140–230 ms** | | |

The revised total is the point of this file. The plan's ≈29–61 ms was arithmetic over the
terms the plan knew about, and it omitted the largest one entirely: two serialised buffers
(103 ms + 18–91 ms) rather than the single "receiver jitter target" the table assumed. The
sender-side rows are still estimates, so the total's low end is soft — but it is soft by a
few milliseconds against a receiver-side floor of ~120 ms that is measured.

Linear-phase EQ still adds ~21.3 ms on top (`FirEngine::new(2048)`, S1-5 not
started). The browser path's floor is a 128-frame render quantum = 2.67 ms.

## After Phases A, B and C: what the code now does, and what is still unmeasured

**This section is not a measurement.** The run above is the only hardware data in this
file, and it predates Phases A, B and C. No device was available when those phases landed, so
what follows is the change to the mechanism, with the predicted effect on each row marked
as such. A phase that cannot show a delta on hardware has not been demonstrated, and the
next field run either produces a new row per phase or the claims here are withdrawn.

Phase C is mostly not a latency phase, and its rows say so: four of the seven items are
defects of *honesty* rather than of timing — a number displayed that the pipeline could not
deliver, a failure with no surface, a counter that was structurally always zero. They are
listed here because §7 of the plan asks for a row per phase and because the only way to
falsify a claim about them is to look at what the code does now, not at a stopwatch.

| Row | Measured (this run) | What changed | Predicted |
|---|---|---|---|
| `receive → decode` — packet buffer dwell | **103.4 ms** | B1/M1: the buffer no longer schedules playout at all. `target_playout_time_us`, the `insert`-time header parse, the clock offset and the 50 ms drop window are gone; it is a reordering window that waits 8 ms **only across a sequence gap** and releases anything in sequence immediately | ~0 ms on a clean link; ≤8 ms across a gap |
| Userspace packet loss | **29% at zero network loss** | A2 stopped discarding late packets; B1 removed the deadline that made them late. There is no longer any code path that deletes a packet the buffer holds — the only way out is release to the decoder, and `nothing_a_receiver_holds_is_ever_discarded_for_being_late` asserts it | 0% at zero network loss |
| Clock skew entering latency | **≈48 ms, millisecond for millisecond** | A1 selects the offset from min-RTT over a window with a feed-forward ppm term; B1 removed the buffer's use of it entirely. The offset now feeds the trace and the ring's absolute reference, neither of which sizes a buffer | 0 ms of skew in the dwell |
| Receiver jitter target (audio ring) | **17.7–91.1 ms** | A1: target from a forgetting histogram's 98th percentile of *relative* delay, not `mean + 3σ` of absolute. B2: PCM floor 20 → 6 ms and ceiling 150 → 120 ms, now that the ring is the only deliberate buffer | ~9–12 ms quiet |
| Ring backlog ceiling | `6 × target` = **900 ms** at a 150 ms target | B2: `2 × target`, floored at `target + 20 ms`, drained per chunk | 28 ms at an 8 ms target; 300 ms worst case |
| ASRC standing error | **±1 ms, uncorrectable** | B2: `error_ms` is `f64` computed from frames — the integer division that truncated every error under 48 frames to exactly zero is gone — and the integrator holds `f64` bits instead of whole units | sub-frame; no dead zone |
| Decoder thread poll | 0–1 ms, 1000 wakeups/s | B4/S1-6: condvar signalled on packet insert, 5 ms bounded wait for the audio thread's filter requests and for a gap whose window expires | ~0 ms, ≤200 wakeups/s idle |
| Browser buffer ceiling | not measured | B3/M9: headroom falls proportionally (~2 s time constant) instead of at a flat 7.8 ms/s, so a link losing one packet per second no longer ratchets upward; `maxTarget` `4×` → `2×` capped at 150 ms; PLL deadband 12% → 2% floored at 1 ms; the integrator no longer decays its learned ppm inside the deadband | settles ~20 ms rather than reaching 600 ms |
| Cold start — "a 2 s send produced **zero** received packets" | **multi-second silent window** | A1/C2: the receiver's ping settles at 1 s steady instead of 15 s, so the radio does not re-enter power-save mid-session. C2 also makes the window *visible* where it cannot be prevented: the sender holds `LinkState::Connecting` until a receiver has answered a ping — it no longer reports "BROADCASTING LIVE" into the dark — and the browser counts the wait out loud instead of showing "Ready" for ten seconds before admitting anything is wrong | first packet within one keepalive interval; a residual window is stated rather than silent |
| Fan-out bandwidth | **grows monotonically** — a receiver that slept or changed IP was sent 375 packets/s for the rest of the session | C2/E7: `ReceiverRegistry` replaces `Vec<SocketAddr>`; discovered receivers expire after 5 s of missed keepalives, the user's typed target is pinned and never expires, and the `/api/listeners` poller merges instead of overwriting (it used to discard the NTP responder's discoveries every 1.5 s) | outbound scales with receivers *present*, not receivers ever seen |
| Advertised buffer depth | UI said **1.5–4 ms** against a measured **~140 ms**, and volunteered a toast recommending the 3 ms preset | C1/U1: the four hardcoded ms mappings collapse into one table; labels name the trade (`Stability ↔ Responsiveness`) instead of a fabricated figure; the suggestion toast is gone until a measured number backs it | the product stops making a claim a stopwatch falsifies; the honest readout is C3's, fed by B2 |
| Stream health surface | **nothing** on either client — not latency, buffer depth, loss, jitter, rate, depth or codec | C3/U2: one strip per client over `getLatencyReportJson()`, the same source the trace uses, so there is no second truth to drift | a broken session is distinguishable from a working one without listening — which matters most for the 29% drop, whose symptom was a *texture*, not a dropout |
| Android reachability | receiver **could not be started without `adb am start`**; one string served as status, error and STT transcript; wake lock expired 10 min into playback, in two places | C4/U3: connect screen with mDNS discovery plus manual entry and PIN; `statusText`/`errorText`/`transcriptText` split; typed connection errors; the wake lock is held for the session by the foreground service; the mic permission is behind an opt-in feature | the app is usable as a product rather than as a development target; playback survives past the first album side |
| Error surface (web) | three `alert()` and two `confirm()` calls; one control (`HUD Mode`) whose only outcome when clicked was an error | C5/U4: non-blocking toasts with ARIA live regions; host-unavailable controls are hidden or disabled-with-reason rather than erroring on click; keyboard and focus order audited | no modal blocks the tab that owns the audio graph; first accessibility pass exists |
| Concealment — browser | `output_l.fill(0.0)` and return: **no PLC, no fade, and no re-prebuffer gate**, so one underrun guaranteed the next | C6/M7: the same `hifi_core::plc::BurgConcealer` the native ring uses, fed the block actually rendered; the S0-7 gate the browser never had, sized from the caller's *live* target rather than a field nothing sets; `concealedFrames` replaces `recoveredPackets`, which no code path could increment | gaps to ~60 ms filled instead of clicked; one outage per gap instead of ~112; the telemetry number is no longer zero by construction |
| Concealment — Android | `decay *= 0.999` on the last sample: a fade to a **constant offset**, ~21 ms time constant | C6/M7: same shared concealer, so the two platforms conceal identically rather than each wrongly in its own way | no DC step at the end of a gap — the acceptance test is the spectral comparison at a fixed synthetic loss rate, still outstanding |
| Dead FEC surface | `xor_recover_batch`, `simd_xor_recover_batch`, `simd_xor_bytes`, `recovered_packets` — exported, uncalled, and with no parity stream to work from since S0-2 | C6/M7: all four deleted. Two node suites that "covered" them were asserting a wire format that never shipped in that shape (an 8-byte header, `0x80` read as parity when it is Opus LBRR) and one of them proved only that XOR is its own inverse; replaced by `format_flags.test.js` and a real `plc_concealment.test.js` against the shipped bundle | the suite's green banner counts assertions about code that exists |

Two structural floors named in the plan are gone rather than reduced: the `50 + 20 = 70 ms`
arithmetic minimum (two serialised buffers, neither aware of the other) and the
self-sustaining drop, which was a feedback loop rather than a tuning error. What is left on
the receive side is one buffer with one owner, so the number the UI shows (U2/C3) can now be
the number that exists.

The acceptance criteria still outstanding, all requiring the phone: `receive → decode` plus
`enqueue → dequeue` summing under 15 ms quiet and 30 ms loaded with underruns no higher
than the Phase A count (B1/B2); `dequeue → render` p99.9 and max over ≥10 minutes with no
412 ms outlier (A3); `baseHeadroom` logged over a 10-minute lossy browser session
showing a non-monotonic trace (B3); and a spectral comparison of concealed against reference
audio at a fixed synthetic loss rate, showing no DC step (C6).

## Not measured: glass-to-ear

**No acoustic end-to-end number exists.** The instrumented receive chain above is
measured; what is still missing is the number that includes the sender's WASAPI period,
the encoder, the DAC and the speaker. It needs a PC and a phone, a two-channel
recording of the sender tap and the receiver output, and a quiet room — none of which
is available to the process writing this file. The procedure is fixed and the tool is
verified, so this is a scheduling gap, not a design gap:

```bash
cargo run --release -p latency-probe -- gen --out stim.wav
```

Play `stim.wav` on the sender; record the receiver's output and a direct tap of the
sender into one 2-channel file; then

```bash
cargo run --release -p latency-probe -- delay --ref stim.reference.wav --rec both.wav --channel 1
```

again with `--channel 0`, and difference the two. `reconcile` compares that against
the instrumented total; the gap is capture hardware plus DAC plus speaker, which is
real and cannot be reduced from Rust.

**Phase 2 is no longer gated.** The plan's condition — "Nothing else lands until there is a
number to compare against" — is satisfied by the hardware run above, and that run reorders
Phase 2: S0-1 (one `TargetController`, and `error_ms` as `f64` instead of the integer
division still live near `dsp.rs:749`) and S3-1 (min-RTT clock sync with a feed-forward ppm
term) come first, because a wrong skew is what inflates `target_buffer_ms`. The packet
jitter buffer's 103 ms standing queue and its self-sustaining too-late drop are a new
finding of their own rank, not covered by any existing plan item.

## Bit-exactness

`hifi-core/tests/bit_exactness.rs` is the gate Phase 3's refactors pass through. Its
fixture is generated rather than committed — a sweep, full-scale square edges, DC, and
denormals, chosen for what a sine wave hides — and the neutral chain's output is
**hashed and the hash asserted**, so any change to the sample path fails
deliberately rather than being discovered later. That is what makes the block-processing
and `f32`-ring rewrites checkable against the thing they replace.

`hifi-streamer-desktop/src/e2e_test.rs` covers the same property across the format
matrix: a tone packed the way the broadcaster packs it, put on the wire, compared
against the analytically expected quantisation — expected error exactly zero for all
six non-lossy formats across 168 cells including the clipping amplitudes, with the
settling lag itself asserted.

One known exception, already recorded as a failing-by-design test:
`asrc_at_unity_ratio_is_not_bit_perfect` — the ASRC has no unity-ratio bypass, so a
0-ppm stream is still resampled, and the "bit-perfect" claim is therefore true of the
DSP stage but not of the pipeline. Worth 2.65 ms to fix; the test's own comment
instructs a future implementer to invert it rather than delete it.

## Reproducing this file

```bash
cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings
```

Green this run: 15 test binaries, 0 failures, no warnings. Plus the arm64-v8a build:

```bash
PATH="/c/android_sdk/cmake/3.22.1/bin:$PATH" ANDROID_NDK_ROOT="C:/android_sdk/ndk/29.0.13846066" CMAKE_GENERATOR=Ninja cargo ndk -t arm64-v8a build --release -p hifi-receive-core
```
