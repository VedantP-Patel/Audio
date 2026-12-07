extern crate alloc;

use alloc::vec::Vec;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Adjustable, Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AsrcMode {
    FastLinear,
    PolyphaseSinc,
    HighResolution,
}

/// Streaming 32-tap Blackman-Harris windowed polyphase sinc resampler (256 phases with
/// linear phase interpolation and 64-bit accumulators).
/// Zero chunk buffering delay (only 15 samples = 0.31 ms half-tap lookahead at 48 kHz)
/// and zero heap allocation on every audio callback.
struct StreamingSinc {
    ring_l: [f64; 64],
    ring_r: [f64; 64],
    write_idx: usize,
    read_pos: f64,
    table: Vec<f64>,
    primed: usize,
}

impl StreamingSinc {
    const TAPS: usize = 32;
    const PHASES: usize = 256;
    const RING_MASK: usize = 63;

    fn new() -> Self {
        let mut table = alloc::vec![0.0f64; Self::TAPS * (Self::PHASES + 1)];
        let half = (Self::TAPS as f64) * 0.5;
        for p in 0..=Self::PHASES {
            let frac = (p as f64) / (Self::PHASES as f64);
            let mut sum = 0.0f64;
            for t in 0..Self::TAPS {
                let x = (t as f64) - half + 1.0 - frac;
                let w = if x.abs() < 1e-9 {
                    1.0
                } else {
                    let pi_x = core::f64::consts::PI * x;
                    let sinc = pi_x.sin() / pi_x;
                    let n = (t as f64) / (Self::TAPS as f64 - 1.0);
                    let window = 0.35875 - 0.48829 * (2.0 * core::f64::consts::PI * n).cos()
                        + 0.14128 * (4.0 * core::f64::consts::PI * n).cos()
                        - 0.01168 * (6.0 * core::f64::consts::PI * n).cos();
                    sinc * window
                };
                table[p * Self::TAPS + t] = w;
                sum += w;
            }
            if sum.abs() > 1e-9 {
                for t in 0..Self::TAPS {
                    table[p * Self::TAPS + t] /= sum;
                }
            }
        }
        Self {
            ring_l: [0.0; 64],
            ring_r: [0.0; 64],
            write_idx: 0,
            read_pos: 0.0,
            table,
            primed: 0,
        }
    }

    fn process_sample<F>(&mut self, step: f64, mut fetch_input: F) -> (f64, f64)
    where
        F: FnMut() -> (f64, f64),
    {
        // Prime half-window once so lookahead taps are valid from sample 0.
        while self.primed < 16 {
            let (l, r) = fetch_input();
            self.ring_l[self.write_idx & Self::RING_MASK] = l;
            self.ring_r[self.write_idx & Self::RING_MASK] = r;
            self.write_idx += 1;
            self.primed += 1;
        }

        // Advance input write pointer to maintain at least 16 frames ahead of read_pos.
        let need_write = (self.read_pos.floor() as usize) + 17;
        while self.write_idx < need_write {
            let (l, r) = fetch_input();
            self.ring_l[self.write_idx & Self::RING_MASK] = l;
            self.ring_r[self.write_idx & Self::RING_MASK] = r;
            self.write_idx += 1;
        }

        let idx_int = self.read_pos.floor() as usize;
        let frac = (self.read_pos - idx_int as f64).clamp(0.0, 0.999_999_999);
        let phase_pos = frac * (Self::PHASES as f64);
        let p0 = (phase_pos as usize).min(Self::PHASES - 1);
        let alpha = phase_pos - (p0 as f64);
        let offset0 = p0 * Self::TAPS;
        let offset1 = offset0 + Self::TAPS;
        let base = idx_int.wrapping_sub(15);

        let mut acc_l = 0.0f64;
        let mut acc_r = 0.0f64;
        for t in 0..Self::TAPS {
            let slot = (base.wrapping_add(t)) & Self::RING_MASK;
            let c0 = self.table[offset0 + t];
            let c1 = self.table[offset1 + t];
            let c = c0 + alpha * (c1 - c0);
            acc_l += self.ring_l[slot] * c;
            acc_r += self.ring_r[slot] * c;
        }

        self.read_pos += step;
        (acc_l, acc_r)
    }
}

pub struct AsrcPllEngine {
    /// `None` means "no resampler could be built" — the engine degrades to
    /// pass-through rather than taking the process with it.
    ///
    /// Three `.unwrap()`s used to stand on the construction sites below, and one of
    /// them ([`Self::set_ratio`]) is reachable **from the Oboe audio callback**: a
    /// stream announcing a nonsense sample rate produced a non-finite ratio,
    /// rubato refused it, and the receiver aborted from its real-time thread. On
    /// Android that takes the host app down, from inside an audio callback, with no
    /// unwind and no log.
    resampler: Option<Async<f32>>,
    pub in_rate: f32,
    pub sample_rate: f32,
    ppm_offset: f32,
    pub mode: AsrcMode,
    pending_interleaved: Vec<f32>,
    chunk_scratch: Vec<f32>,
    out_buffer: Vec<[f32; 2]>,
    out_raw_scratch: Vec<f32>,
    out_idx: usize,
    /// A3: the geometry most recently asked of an [`AsrcHandoff`], so the audio thread
    /// asks once per change rather than once per callback. Cleared when the matching
    /// table is adopted, or when a differing request supersedes it.
    requested: Option<TableGeometry>,
    streaming_sinc: StreamingSinc,
}

/// Sinc table geometry and input chunk size for a quality mode.
const fn mode_params(mode: AsrcMode) -> (usize, usize, usize) {
    match mode {
        AsrcMode::FastLinear => (32, 64, 64),
        AsrcMode::PolyphaseSinc => (96, 128, 64),
        AsrcMode::HighResolution => (256, 256, 128),
    }
}

/// A resample ratio rubato will accept, or `None` if the rates are nonsense.
///
/// A zero or negative input rate gives infinity or a negative ratio, and `NaN`
/// propagates from either rate. All three are rejected by rubato — which is
/// correct, and used to be fatal.
fn checked_ratio(out_rate: f32, in_rate: f32) -> Option<f64> {
    let ratio = f64::from(out_rate) / f64::from(in_rate);
    (ratio.is_finite() && ratio > 0.0).then_some(ratio)
}

/// Build a sinc resampler, or `None` if rubato refuses the parameters.
fn build_sinc(ratio: f64, mode: AsrcMode) -> Option<Async<f32>> {
    let (sinc_len, oversampling_factor, chunk_size) = mode_params(mode);
    let params = SincInterpolationParameters {
        sinc_len,
        f_cutoff: Some(0.95),
        interpolation: SincInterpolationType::Cubic,
        oversampling_factor,
        window: WindowFunction::BlackmanHarris2,
    };
    Async::<f32>::new_sinc(ratio, 2.0, &params, chunk_size, 2, FixedAsync::Input).ok()
}

/// Everything a sinc table is determined by.
///
/// A3: the audio callback is allowed to *name* a geometry — that is three float
/// comparisons — but not to build one. Naming and building used to be the same call
/// ([`AsrcPllEngine::set_ratio`], [`AsrcPllEngine::set_mode`]), which is how a
/// 256 KB-to-4 MB allocation ended up inside a 5333 µs real-time deadline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TableGeometry {
    pub in_rate: f32,
    pub out_rate: f32,
    pub mode: AsrcMode,
}

impl TableGeometry {
    /// Whether two geometries mean the same table. Rates are compared with a 0.5 Hz
    /// tolerance because both sides are whole hertz in practice and sub-hertz
    /// differences are drift, which the ppm offset absorbs without a rebuild.
    #[must_use]
    pub fn is_same_as(&self, other: &Self) -> bool {
        const RATE_EPSILON_HZ: f32 = 0.5;
        self.mode == other.mode
            && (self.in_rate - other.in_rate).abs() < RATE_EPSILON_HZ
            && (self.out_rate - other.out_rate).abs() < RATE_EPSILON_HZ
    }
}

/// A table built off the audio thread, waiting to be adopted by it.
pub struct PreparedTable {
    resampler: Async<f32>,
    geometry: TableGeometry,
}

/// The channel by which sinc tables are built on one thread and installed on another.
///
/// A3/M5. The three parameter setters called from `on_audio_ready` are the reason this
/// exists: `set_ratio` and `set_mode` each call `build_sinc`, which allocates and fills
/// a table of 64 to 1024 taps × the same oversampling factor, and both were reachable
/// from the Oboe callback. Whether or not they turn out to be the 412 ms stall — the
/// gap-versus-span split in [`crate::render_diag`] is what answers that — an allocating
/// rebuild on a real-time thread is wrong on its own terms.
///
/// The protocol is three lock-free queues and no blocking anywhere:
///
/// 1. the audio thread [`Self::request`]s a geometry (one `force_push` of 12 bytes),
/// 2. a worker calls [`Self::serve`], which builds the table and parks it,
/// 3. the audio thread calls [`AsrcPllEngine::adopt_prepared`], which swaps the pointer
///    and hands the displaced table back through `retired`,
/// 4. the worker calls [`Self::reclaim`], and the **free** happens there.
///
/// Step 4 matters as much as step 2: dropping a multi-megabyte `Vec` is a `free`, and a
/// `free` can take a lock inside the allocator. Both the allocation and the
/// deallocation have to leave the callback, not just the allocation.
#[derive(Debug)]
pub struct AsrcHandoff {
    requests: crossbeam_queue::ArrayQueue<TableGeometry>,
    prepared: crossbeam_queue::ArrayQueue<PreparedTable>,
    retired: crossbeam_queue::ArrayQueue<Async<f32>>,
    built: core::sync::atomic::AtomicU64,
    adopted: core::sync::atomic::AtomicU64,
    /// Geometries the worker refused to build. A non-zero count with a stream that
    /// sounds wrong means the ASRC is running a ratio it was asked to abandon.
    refused: core::sync::atomic::AtomicU64,
}

impl core::fmt::Debug for PreparedTable {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PreparedTable")
            .field("geometry", &self.geometry)
            .finish_non_exhaustive()
    }
}

impl Default for AsrcHandoff {
    fn default() -> Self {
        Self::new()
    }
}

impl AsrcHandoff {
    /// Depth of each queue.
    ///
    /// Two, not one: a request arriving while the worker is mid-build must not evict the
    /// one being built, and a prepared table waiting to be adopted must not be evicted
    /// by the next one — the callback adopts within one period, so two is a full period
    /// of slack. Deeper would only queue work that is already obsolete, since a newer
    /// geometry always supersedes an older one.
    const DEPTH: usize = 2;

    #[must_use]
    pub fn new() -> Self {
        Self {
            requests: crossbeam_queue::ArrayQueue::new(Self::DEPTH),
            prepared: crossbeam_queue::ArrayQueue::new(Self::DEPTH),
            retired: crossbeam_queue::ArrayQueue::new(Self::DEPTH * 2),
            built: core::sync::atomic::AtomicU64::new(0),
            adopted: core::sync::atomic::AtomicU64::new(0),
            refused: core::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Audio thread: ask for a table. Never blocks, never allocates, never fails in a
    /// way the caller has to handle — `force_push` evicts the oldest pending geometry,
    /// which is the correct policy because a newer geometry is what the stream is
    /// actually doing now.
    pub fn request(&self, geometry: TableGeometry) {
        let _ = self.requests.force_push(geometry);
    }

    /// Worker thread: build at most one pending table. Returns `true` if it did work,
    /// so a poll loop can distinguish "nothing to do" from "built one".
    pub fn serve(&self) -> bool {
        let Some(geometry) = self.requests.pop() else {
            return false;
        };
        let Some(ratio) = checked_ratio(geometry.out_rate, geometry.in_rate) else {
            self.refused
                .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            log::warn!(
                "ASRC: {}->{} Hz is not a valid ratio; keeping the current table",
                geometry.in_rate,
                geometry.out_rate
            );
            return true;
        };
        let Some(resampler) = build_sinc(ratio, geometry.mode) else {
            self.refused
                .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            log::warn!(
                "ASRC: rubato refused a table for {}->{} Hz",
                geometry.in_rate,
                geometry.out_rate
            );
            return true;
        };
        self.built
            .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        // An evicted prepared table goes to `retired` rather than being dropped here.
        // Dropping it here would be correct — this is the worker — but routing it
        // through one path keeps the accounting in `reclaim` complete.
        if let Some(evicted) = self.prepared.force_push(PreparedTable {
            resampler,
            geometry,
        }) {
            let _ = self.retired.force_push(evicted.resampler);
        }
        true
    }

    /// Worker thread: free the tables the audio thread displaced. Returns how many.
    pub fn reclaim(&self) -> usize {
        let mut freed = 0;
        while self.retired.pop().is_some() {
            freed += 1;
        }
        freed
    }

    /// Tables built, tables adopted, geometries refused.
    #[must_use]
    pub fn counters(&self) -> (u64, u64, u64) {
        use core::sync::atomic::Ordering::Relaxed;
        (
            self.built.load(Relaxed),
            self.adopted.load(Relaxed),
            self.refused.load(Relaxed),
        )
    }
}

impl AsrcPllEngine {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let in_rate = 48000.0;
        // Falls back to a 1:1 fast-linear table if the caller's rate is nonsense,
        // and to pass-through if even that is refused. Neither path panics.
        let resampler = checked_ratio(sample_rate, in_rate)
            .and_then(|ratio| build_sinc(ratio, AsrcMode::PolyphaseSinc))
            .or_else(|| build_sinc(1.0, AsrcMode::FastLinear));

        if resampler.is_none() {
            log::warn!("ASRC could not be constructed for {sample_rate} Hz; running pass-through");
        }

        Self {
            resampler,
            in_rate,
            sample_rate,
            ppm_offset: 0.0,
            mode: AsrcMode::PolyphaseSinc,
            pending_interleaved: Vec::with_capacity(4096 * 2),
            chunk_scratch: Vec::with_capacity(4096 * 2),
            out_buffer: Vec::with_capacity(4096),
            out_raw_scratch: Vec::with_capacity(4096 * 2),
            out_idx: 0,
            requested: None,
            streaming_sinc: StreamingSinc::new(),
        }
    }

    /// The geometry this engine is currently running.
    #[must_use]
    pub fn geometry(&self) -> TableGeometry {
        TableGeometry {
            in_rate: self.in_rate,
            out_rate: self.sample_rate,
            mode: self.mode,
        }
    }

    /// Audio thread: ask a worker for `wanted` if it is not what we are already running
    /// or already waiting for. Returns `true` if a request was posted.
    ///
    /// This replaces the `set_ratio` / `set_mode` calls in the Oboe callback. The cost
    /// is three float comparisons and, on an actual change, one 16-byte queue push —
    /// against the multi-megabyte allocation those setters performed in place.
    pub fn request_geometry(&mut self, handoff: &AsrcHandoff, wanted: TableGeometry) -> bool {
        if self.geometry().is_same_as(&wanted) {
            // Already running it. Clear any stale request so an in-flight table for a
            // geometry we have since returned to is not adopted twice.
            self.requested = None;
            return false;
        }
        if self.requested.is_some_and(|r| r.is_same_as(&wanted)) {
            return false; // Already asked; the worker has not answered yet.
        }
        self.requested = Some(wanted);
        handoff.request(wanted);
        true
    }

    /// Audio thread: install a prepared table if one is waiting. Returns `true` if a
    /// table was adopted.
    ///
    /// The work here is a pointer swap and one queue push. The displaced table is *not*
    /// dropped — dropping it is a `free`, which can take the allocator's lock, so it
    /// goes back through `retired` for [`AsrcHandoff::reclaim`] to free off-thread.
    pub fn adopt_prepared(&mut self, handoff: &AsrcHandoff) -> bool {
        let Some(prepared) = handoff.prepared.pop() else {
            return false;
        };
        self.in_rate = prepared.geometry.in_rate;
        self.sample_rate = prepared.geometry.out_rate;
        self.mode = prepared.geometry.mode;
        if self
            .requested
            .is_some_and(|r| r.is_same_as(&prepared.geometry))
        {
            self.requested = None;
        }

        let mut resampler = prepared.resampler;
        // Positive ppm asks to consume input faster -> fewer outputs per input -> divide by (1 + ppm).
        let relative = 1.0 / (1.0 + f64::from(self.ppm_offset) * 1e-6);
        let _ = resampler.set_resample_ratio_relative(relative, false);

        if let Some(displaced) = self.resampler.replace(resampler) {
            let _ = handoff.retired.force_push(displaced);
        }
        // Output already produced by the old table stays valid — it is finished audio at
        // the old ratio. The *input* staging buffer does not: the new table asks for a
        // different chunk size, and `process_sample` refills to whatever it asks for, so
        // partial content is simply carried forward. Nothing to clear.
        handoff
            .adopted
            .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        true
    }

    /// Rebuild the table in place, on the calling thread.
    ///
    /// Retained for the desktop and test paths, which are not real-time and for which a
    /// synchronous rebuild is simpler and correct. **Not** for an audio callback: use
    /// [`Self::request_geometry`] and [`Self::adopt_prepared`] there.
    pub fn set_mode(&mut self, mode: AsrcMode) {
        if self.mode == mode {
            return;
        }
        let Some(ratio) = checked_ratio(self.sample_rate, self.in_rate) else {
            return;
        };
        // Keep the working resampler if the new table cannot be built. A refused
        // mode change is a mode change that did not happen, not a crash.
        if let Some(built) = build_sinc(ratio, mode) {
            self.mode = mode;
            self.resampler = Some(built);
            let relative = 1.0 / (1.0 + f64::from(self.ppm_offset) * 1e-6);
            if let Some(r) = self.resampler.as_mut() {
                let _ = r.set_resample_ratio_relative(relative, false);
            }
        } else {
            log::warn!("ASRC mode change refused by the resampler; keeping the current table");
        }
    }

    pub fn set_ppm_offset(&mut self, ppm: f32) {
        self.ppm_offset = ppm.clamp(-5000.0, 5000.0);
        // `rubato` ratio is `out_rate / in_rate`: consuming input faster (+ppm) means
        // fewer output frames per input frame -> reciprocal relative ratio.
        let ratio = 1.0 / (1.0 + f64::from(self.ppm_offset) * 1e-6);
        if let Some(r) = self.resampler.as_mut() {
            let _ = r.set_resample_ratio_relative(ratio, true);
        }
    }

    #[must_use]
    pub fn get_current_ppm(&self) -> f32 {
        self.ppm_offset
    }

    #[must_use]
    pub fn get_phase_increment(&self) -> f64 {
        f64::from(self.sample_rate) / f64::from(self.in_rate)
            * (1.0 + f64::from(self.ppm_offset) * 1e-6)
    }

    pub fn set_ratio(&mut self, input_rate: f32, output_rate: f32) {
        // Rebuilding the resampler allocates a multi-megabyte sinc table, so only
        // do it for a genuine rate change. Sub-Hz differences are drift, not a new
        // rate, and are absorbed by the PPM offset instead.
        const RATE_EPSILON_HZ: f32 = 0.5;
        if (self.in_rate - input_rate).abs() < RATE_EPSILON_HZ
            && (self.sample_rate - output_rate).abs() < RATE_EPSILON_HZ
        {
            return;
        }
        // Validate *before* committing the new rates: adopting a rate the
        // resampler cannot represent would leave the engine describing a
        // conversion it is not performing.
        let Some(ratio) = checked_ratio(output_rate, input_rate) else {
            log::warn!("ASRC rate change to {input_rate}->{output_rate} Hz is not a valid ratio");
            return;
        };
        let Some(built) = build_sinc(ratio, self.mode) else {
            log::warn!("ASRC could not build a table for {input_rate}->{output_rate} Hz");
            return;
        };
        self.in_rate = input_rate;
        self.sample_rate = output_rate;
        self.resampler = Some(built);
        let relative = 1.0 / (1.0 + f64::from(self.ppm_offset) * 1e-6);
        if let Some(r) = self.resampler.as_mut() {
            let _ = r.set_resample_ratio_relative(relative, false);
        }
    }

    pub fn process_sample<F>(&mut self, mut fetch_input: F) -> (f64, f64)
    where
        F: FnMut() -> (f64, f64),
    {
        // FastLinear and PolyphaseSinc use the zero-chunk streaming polyphase sinc
        // interpolator (~0.31 ms group delay vs ~2.33 ms chunked rubato) for live playback.
        if !matches!(self.mode, AsrcMode::HighResolution)
            && self.in_rate > 0.0
            && self.sample_rate > 0.0
        {
            let step = (f64::from(self.in_rate) / f64::from(self.sample_rate))
                * (1.0 + f64::from(self.ppm_offset) * 1e-6);
            return self.streaming_sinc.process_sample(step, fetch_input);
        }

        if self.out_idx < self.out_buffer.len() {
            let sample = self.out_buffer[self.out_idx];
            self.out_idx += 1;
            return (f64::from(sample[0]), f64::from(sample[1]));
        }

        self.out_buffer.clear();
        self.out_idx = 0;

        // Pass-through when there is no resampler: the caller still gets audio, at
        // the wrong rate, which drifts. That is a degradation with a symptom, and
        // strictly better than the abort this used to be.
        let Some(resampler) = self.resampler.as_mut() else {
            return fetch_input();
        };

        let required_input_frames = resampler.input_frames_next();

        while self.pending_interleaved.len() / 2 < required_input_frames {
            let (l, r) = fetch_input();
            self.pending_interleaved.push(l as f32);
            self.pending_interleaved.push(r as f32);
        }

        self.chunk_scratch.clear();
        self.chunk_scratch
            .extend(self.pending_interleaved.drain(..required_input_frames * 2));

        let _ = self.process_chunk_scratch(required_input_frames);

        if self.out_idx < self.out_buffer.len() {
            let sample = self.out_buffer[self.out_idx];
            self.out_idx += 1;
            (f64::from(sample[0]), f64::from(sample[1]))
        } else {
            (0.0, 0.0)
        }
    }

    fn process_chunk_scratch(&mut self, required_input_frames: usize) -> bool {
        let Some(resampler) = self.resampler.as_mut() else {
            return false;
        };
        let out_max = resampler.output_frames_max();
        let needed = out_max * 2;
        if self.out_raw_scratch.len() < needed {
            self.out_raw_scratch.resize(needed, 0.0);
        }
        let Ok(in_adapter) = InterleavedSlice::new(&self.chunk_scratch, 2, required_input_frames)
        else {
            return false;
        };
        let Ok(mut out_adapter) =
            InterleavedSlice::new_mut(&mut self.out_raw_scratch[..needed], 2, out_max)
        else {
            return false;
        };
        if let Ok((_in_used, out_written)) =
            resampler.process_into_buffer(&in_adapter, &mut out_adapter, None)
        {
            let out_slice: &[[f32; 2]] =
                bytemuck::cast_slice(&self.out_raw_scratch[..out_written * 2]);
            self.out_buffer.clear();
            self.out_buffer.extend_from_slice(out_slice);
            self.out_idx = 0;
            true
        } else {
            false
        }
    }

    /// Resample `input`, **appending** the result to `out`.
    ///
    /// RT-06: [`Self::process_chunk`] allocates a fresh `Vec` on every call, and
    /// its caller on the desktop sender's capture thread calls it once per audio
    /// buffer — around a hundred times a second, on a thread where `malloc` can
    /// block on an allocator lock held by any other thread in the process. This
    /// is the same routine writing into a buffer the caller owns and keeps.
    ///
    /// `out` is appended to rather than cleared, so a caller accumulating several
    /// chunks does not need a second copy to concatenate them.
    pub fn process_chunk_into(
        &mut self,
        input: &[(f32, f32)],
        out: &mut alloc::vec::Vec<(f32, f32)>,
    ) {
        for &(l, r) in input {
            self.pending_interleaved.push(l);
            self.pending_interleaved.push(r);
        }

        let expected_out = (input.len() as f32 * self.sample_rate / self.in_rate).ceil() as usize;
        // `reserve`, not `with_capacity`: the point of this entry point is that the
        // caller's allocation is already there to be reused.
        out.reserve(expected_out + self.out_buffer.len().saturating_sub(self.out_idx));

        while self.out_idx < self.out_buffer.len() {
            let sample = self.out_buffer[self.out_idx];
            self.out_idx += 1;
            out.push((sample[0], sample[1]));
        }

        loop {
            let Some(required) = self
                .resampler
                .as_ref()
                .map(rubato::Resampler::input_frames_next)
            else {
                // No resampler: hand the input straight through rather than
                // silently dropping it.
                for pair in self.pending_interleaved.chunks_exact(2) {
                    out.push((pair[0], pair[1]));
                }
                self.pending_interleaved.clear();
                break;
            };
            if self.pending_interleaved.len() / 2 < required {
                break;
            }

            self.chunk_scratch.clear();
            self.chunk_scratch
                .extend(self.pending_interleaved.drain(..required * 2));

            if self.process_chunk_scratch(required) {
                while self.out_idx < self.out_buffer.len() {
                    let sample = self.out_buffer[self.out_idx];
                    self.out_idx += 1;
                    out.push((sample[0], sample[1]));
                }
            } else {
                break;
            }
        }
    }

    /// Resample `input` into a freshly allocated `Vec`.
    ///
    /// Convenient, and correct off the audio thread. On one, use
    /// [`Self::process_chunk_into`] — this is a thin wrapper over it, so the two
    /// cannot disagree about the resampling itself.
    pub fn process_chunk(&mut self, input: &[(f32, f32)]) -> alloc::vec::Vec<(f32, f32)> {
        let mut out = alloc::vec::Vec::new();
        self.process_chunk_into(input, &mut out);
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a panicking test is a failing test")]
mod tests {
    use super::{AsrcHandoff, AsrcMode, AsrcPllEngine, TableGeometry};

    /// The handoff is shared by an `Arc` between the Oboe callback and a worker, so it
    /// has to be `Send + Sync`. Asserted here rather than discovered at the wiring site,
    /// where the error would name `Arc` and not the reason.
    #[test]
    fn the_handoff_can_cross_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<AsrcHandoff>();
    }

    /// A3: the whole point of the handoff — the audio thread never builds. Requesting is
    /// a queue push, serving happens elsewhere, adopting is a pointer swap, and the
    /// displaced table is freed by the worker rather than by the callback.
    #[test]
    fn a_table_is_built_off_thread_and_adopted_by_a_swap() {
        let handoff = AsrcHandoff::new();
        let mut engine = AsrcPllEngine::new(48_000.0);

        let wanted = TableGeometry {
            in_rate: 44_100.0,
            out_rate: 48_000.0,
            mode: AsrcMode::PolyphaseSinc,
        };
        assert!(engine.request_geometry(&handoff, wanted));
        // Nothing has changed on the engine yet: the request is not the change.
        assert!((engine.in_rate - 48_000.0).abs() < f32::EPSILON);
        assert!(!engine.adopt_prepared(&handoff), "adopted before any build");

        assert!(handoff.serve(), "worker had nothing to build");
        assert!(engine.adopt_prepared(&handoff));
        assert!((engine.in_rate - 44_100.0).abs() < f32::EPSILON);
        assert!((engine.sample_rate - 48_000.0).abs() < f32::EPSILON);

        // The displaced table is queued for the worker, not dropped in the callback.
        assert_eq!(
            handoff.reclaim(),
            1,
            "the old table was freed on the wrong thread"
        );
        let (built, adopted, refused) = handoff.counters();
        assert_eq!((built, adopted, refused), (1, 1, 0));
    }

    /// Asking every callback would push 375 times a second for one change. The engine
    /// remembers what it asked for, so a repeated ask while the build is in flight is
    /// three float comparisons and nothing else.
    #[test]
    fn requesting_the_same_geometry_twice_asks_once() {
        let handoff = AsrcHandoff::new();
        let mut engine = AsrcPllEngine::new(48_000.0);
        let wanted = TableGeometry {
            in_rate: 96_000.0,
            out_rate: 48_000.0,
            mode: AsrcMode::PolyphaseSinc,
        };
        assert!(engine.request_geometry(&handoff, wanted));
        for _ in 0..64 {
            assert!(!engine.request_geometry(&handoff, wanted));
        }
        assert!(handoff.serve());
        assert!(!handoff.serve(), "a second table was built for one request");
    }

    /// The geometry already running is not a change. Sub-hertz differences are drift,
    /// which the ppm offset absorbs — rebuilding for them would rebuild continuously.
    #[test]
    fn the_current_geometry_and_sub_hertz_drift_are_not_requests() {
        let handoff = AsrcHandoff::new();
        let mut engine = AsrcPllEngine::new(48_000.0);
        let current = engine.geometry();
        assert!(!engine.request_geometry(&handoff, current));
        assert!(!engine.request_geometry(
            &handoff,
            TableGeometry {
                in_rate: current.in_rate + 0.25,
                out_rate: current.out_rate - 0.25,
                mode: current.mode,
            }
        ));
        assert!(!handoff.serve());
    }

    /// A nonsense rate is refused by the worker, on the worker's thread, and the engine
    /// keeps running the table it has. This used to be an `.unwrap()` inside the audio
    /// callback.
    #[test]
    fn a_nonsense_rate_is_refused_without_disturbing_the_engine() {
        let handoff = AsrcHandoff::new();
        let mut engine = AsrcPllEngine::new(48_000.0);
        assert!(engine.request_geometry(
            &handoff,
            TableGeometry {
                in_rate: 0.0,
                out_rate: 48_000.0,
                mode: AsrcMode::FastLinear,
            }
        ));
        assert!(handoff.serve(), "the worker ignored the request entirely");
        assert!(!engine.adopt_prepared(&handoff));
        assert!((engine.in_rate - 48_000.0).abs() < f32::EPSILON);
        assert_eq!(handoff.counters().2, 1, "the refusal was not counted");
    }

    /// The drift correction must survive a rebuild. It is the output of a PI controller
    /// with seconds of history; discarding it on a rate change would step the ring depth
    /// by however much ppm it had earned.
    #[test]
    fn adopting_a_table_carries_the_ppm_offset_across() {
        let handoff = AsrcHandoff::new();
        let mut engine = AsrcPllEngine::new(48_000.0);
        engine.set_ppm_offset(250.0);
        assert!(engine.request_geometry(
            &handoff,
            TableGeometry {
                in_rate: 44_100.0,
                out_rate: 48_000.0,
                mode: AsrcMode::PolyphaseSinc,
            }
        ));
        assert!(handoff.serve());
        assert!(engine.adopt_prepared(&handoff));
        assert!((engine.get_current_ppm() - 250.0).abs() < f32::EPSILON);
    }

    // `Vec` from the std prelude, not the crate's `alloc` alias: `use` paths in a
    // nested module resolve from the crate root, where `alloc` is not in the
    // extern prelude, and these tests only ever run on a std target anyway.

    /// A ramp is enough to make a resampler's output order and length observable;
    /// a constant would hide both.
    fn ramp(frames: usize) -> Vec<(f32, f32)> {
        (0..frames)
            .map(|i| {
                let x = i as f32 / frames as f32;
                (x, -x)
            })
            .collect()
    }

    /// The wrapper delegates, so the two entry points must produce identical
    /// samples given identical state and input — bit for bit, since one is
    /// literally the other.
    #[test]
    fn into_and_owning_forms_agree_bit_for_bit() {
        let mut a = AsrcPllEngine::new(48_000.0);
        let mut b = AsrcPllEngine::new(48_000.0);
        a.set_ratio(44_100.0, 48_000.0);
        b.set_ratio(44_100.0, 48_000.0);

        let mut into = Vec::new();
        let mut total = 0usize;
        for block in 0..8 {
            let input = ramp(128 + block * 16);
            let owned = a.process_chunk(&input);

            into.clear();
            b.process_chunk_into(&input, &mut into);

            assert_eq!(owned.len(), into.len(), "block {block}");
            for (i, (o, n)) in owned.iter().zip(&into).enumerate() {
                assert_eq!(o.0.to_bits(), n.0.to_bits(), "block {block} frame {i} left");
                assert_eq!(
                    o.1.to_bits(),
                    n.1.to_bits(),
                    "block {block} frame {i} right"
                );
            }
            total += into.len();
        }
        assert!(total > 0, "8 blocks of 44.1k -> 48k produced no output");
    }

    /// `process_chunk_into` appends. A caller accumulating chunks depends on it,
    /// and a caller reusing one buffer depends on `clear()` being *its* job.
    #[test]
    fn into_appends_rather_than_replacing() {
        let mut engine = AsrcPllEngine::new(48_000.0);
        engine.set_ratio(48_000.0, 48_000.0);

        let mut out = Vec::new();
        engine.process_chunk_into(&ramp(256), &mut out);
        let after_first = out.len();
        engine.process_chunk_into(&ramp(256), &mut out);

        assert!(after_first > 0);
        assert!(
            out.len() > after_first,
            "second call replaced {after_first} frames instead of appending"
        );
    }

    /// The reuse this exists for: the same buffer, cleared and refilled, must not
    /// grow its allocation once it has seen the steady-state block size.
    #[test]
    fn reused_buffer_stops_reallocating() {
        let mut engine = AsrcPllEngine::new(48_000.0);
        engine.set_ratio(44_100.0, 48_000.0);

        let mut out = Vec::new();
        // Warm up: capacity settles at whatever the largest block needs.
        for _ in 0..16 {
            out.clear();
            engine.process_chunk_into(&ramp(480), &mut out);
        }
        let settled = out.capacity();
        for _ in 0..64 {
            out.clear();
            engine.process_chunk_into(&ramp(480), &mut out);
        }
        assert_eq!(
            out.capacity(),
            settled,
            "capacity still growing after warm-up, so this still allocates per call"
        );
    }

    #[test]
    fn positive_ppm_consumes_more_input_frames_across_streaming_and_rubato() {
        for mode in [AsrcMode::PolyphaseSinc, AsrcMode::HighResolution] {
            let mut engine = AsrcPllEngine::new(48_000.0);
            engine.set_mode(mode);
            engine.set_ratio(48_000.0, 48_000.0);
            engine.set_ppm_offset(2_000.0); // +0.2% speedup

            let mut fetched = 0usize;
            for _ in 0..4_800 {
                let _ = engine.process_sample(|| {
                    fetched += 1;
                    (0.1, -0.1)
                });
            }
            assert!(
                fetched > 4_804,
                "mode {mode:?} with +2000 ppm should consume ~4810 inputs for 4800 outputs, got {fetched}"
            );
        }
    }

    #[test]
    fn interpolated_streaming_sinc_maintains_pure_tone_snr_under_fractional_drift() {
        let mut engine = AsrcPllEngine::new(48_000.0);
        engine.set_mode(AsrcMode::PolyphaseSinc);
        engine.set_ratio(48_000.0, 48_000.0);
        engine.set_ppm_offset(350.0);

        let mut idx = 0usize;
        let w = 2.0 * core::f64::consts::PI * 997.0 / 48_000.0;
        // Settle initial half-window group delay (~15 samples).
        for _ in 0..64 {
            let _ = engine.process_sample(|| {
                let s = (w * idx as f64).sin();
                idx += 1;
                (s, s)
            });
        }

        // Fit ideal shifted sine energy vs residual quantization error over 512 samples.
        let step = 1.0 + 350e-6;
        let mut sig_energy = 0.0f64;
        let mut err_energy = 0.0f64;
        // Estimate exact phase offset at sample 0 of the measurement window.
        let mut outputs = Vec::with_capacity(512);
        for _ in 0..512 {
            outputs.push(
                engine
                    .process_sample(|| {
                        let s = (w * idx as f64).sin();
                        idx += 1;
                        (s, s)
                    })
                    .0,
            );
        }
        // Best linear combination of cos/sin at drifted angular frequency checks distortion + noise.
        let w_out = w * step;
        let mut cc = 0.0;
        let mut ss = 0.0;
        let mut cs = 0.0;
        let mut cy = 0.0;
        let mut sy = 0.0;
        for (n, &y) in outputs.iter().enumerate() {
            let c = (w_out * n as f64).cos();
            let s = (w_out * n as f64).sin();
            cc += c * c;
            ss += s * s;
            cs += c * s;
            cy += c * y;
            sy += s * y;
            sig_energy += y * y;
        }
        let det = cc * ss - cs * cs;
        let a = (ss * cy - cs * sy) / det;
        let b = (cc * sy - cs * cy) / det;
        for (n, &y) in outputs.iter().enumerate() {
            let fit = a * (w_out * n as f64).cos() + b * (w_out * n as f64).sin();
            let err = y - fit;
            err_energy += err * err;
        }
        let snr_db = 10.0 * (sig_energy / err_energy.max(1e-18)).log10();
        assert!(
            snr_db > 75.0,
            "interpolated StreamingSinc SFDR/SNR too low under drift: {snr_db:.2} dB"
        );
    }
}
