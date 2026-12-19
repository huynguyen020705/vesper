//! High-precision dual-backend resampler:
//! - **Linear Phase:** synchronous FFT Windowed-Sinc resampling (`rubato::Fft<f64>`).
//! - **Minimum Phase:** true causal polyphase minimum-phase FIR interpolator derived from
//!   a windowed-sinc prototype via real-cepstrum Hilbert phase reconstruction (`rustfft`),
//!   eliminating pre-ringing while keeping throughput far above real-time even at 384 kHz.

use std::f64::consts::PI;

use audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler, WindowFunction};
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;

use crate::audio::types::{AudioError, FilterPhase, FilterRollOff, UpsamplingMode};

/// Target chunk size (frames) fed to `rubato::Fft`.
const RESAMPLER_CHUNK_FRAMES: usize = 1024;
/// Number of polyphase branches for the true minimum-phase FIR interpolator.
const POLY_PHASES: usize = 256;

/// Resolves the target sample rate given an [`UpsamplingMode`] and optional DAC capability list.
///
/// Returns `(resolved_rate, optional_warning_message)`.
pub fn resolve_target_sample_rate(
    source_rate: u32,
    mode: UpsamplingMode,
    dac_supported_rates: &[u32],
) -> (u32, Option<String>) {
    let desired = match mode {
        UpsamplingMode::Off => return (source_rate, None),
        UpsamplingMode::Integer2x => source_rate.saturating_mul(2),
        UpsamplingMode::Integer4x => source_rate.saturating_mul(4),
        UpsamplingMode::FixedRate(r) => r,
    };

    if dac_supported_rates.is_empty() || dac_supported_rates.contains(&desired) {
        return (desired, None);
    }

    // Choose the highest rate supported by the DAC that does not exceed `desired`,
    // otherwise fall back to the highest overall rate the DAC reports.
    let mut sorted = dac_supported_rates.to_vec();
    sorted.sort_unstable();
    let best = sorted
        .iter()
        .copied()
        .rfind(|&r| r <= desired)
        .or_else(|| sorted.last().copied())
        .unwrap_or(source_rate);

    let msg = format!(
        "Target {} Hz is not supported by DAC — using {} Hz",
        desired, best
    );
    (best, Some(msg))
}

struct LinearFftBackend {
    resampler: Fft<f64>,
    channels: usize,
    pending_in: Vec<f64>,
    out_scratch: Vec<f64>,
}

impl LinearFftBackend {
    fn new(
        input_rate: u32,
        output_rate: u32,
        channels: usize,
        roll_off: FilterRollOff,
    ) -> Result<Self, AudioError> {
        let (sub_chunks, window) = match roll_off {
            FilterRollOff::Steep => (2, WindowFunction::BlackmanHarris2),
            FilterRollOff::Gentle => (4, WindowFunction::Hann2),
        };
        let resampler = Fft::<f64>::new_custom(
            input_rate as usize,
            output_rate as usize,
            RESAMPLER_CHUNK_FRAMES,
            sub_chunks,
            channels,
            window,
            FixedSync::Input,
        )
        .map_err(|e| AudioError::Dsp(format!("failed to create rubato FFT resampler: {e}")))?;

        let in_req = resampler.input_frames_next().max(RESAMPLER_CHUNK_FRAMES);
        let out_max = resampler.output_frames_max();

        Ok(Self {
            resampler,
            channels,
            pending_in: Vec::with_capacity(in_req * channels * 2),
            out_scratch: vec![0.0f64; out_max * channels],
        })
    }

    fn reset(&mut self) {
        self.resampler.reset();
        self.pending_in.clear();
    }

    fn process_interleaved(
        &mut self,
        input: &[f64],
        out: &mut Vec<f64>,
    ) -> Result<usize, AudioError> {
        let ch = self.channels;
        self.pending_in.extend_from_slice(input);

        let mut total_written = 0usize;
        let out_cap_frames = self.out_scratch.len() / ch;
        let indexing = Indexing::new();

        let mut consumed = 0usize;
        loop {
            let chunk_frames = self.resampler.input_frames_next();
            let chunk_samples = chunk_frames * ch;
            if self.pending_in.len() - consumed < chunk_samples {
                break;
            }
            let block = &self.pending_in[consumed..consumed + chunk_samples];
            let in_adapter = InterleavedSlice::new(block, ch, chunk_frames)
                .map_err(|e| AudioError::Dsp(format!("resampler input adapter error: {e}")))?;
            let mut out_adapter =
                InterleavedSlice::new_mut(&mut self.out_scratch, ch, out_cap_frames).map_err(
                    |e| AudioError::Dsp(format!("resampler output adapter error: {e}")),
                )?;

            let (_read, written) = self
                .resampler
                .process_into_buffer(&in_adapter, &mut out_adapter, Some(&indexing))
                .map_err(|e| AudioError::Dsp(format!("resampler process error: {e}")))?;

            out.extend_from_slice(&self.out_scratch[..written * ch]);
            total_written += written;
            consumed += chunk_samples;
        }

        if consumed > 0 {
            self.pending_in.drain(..consumed);
        }
        Ok(total_written)
    }

    fn flush(&mut self, out: &mut Vec<f64>) -> Result<usize, AudioError> {
        if self.pending_in.is_empty() {
            return Ok(0);
        }
        let ch = self.channels;
        let partial_frames = self.pending_in.len() / ch;
        if partial_frames == 0 {
            self.pending_in.clear();
            return Ok(0);
        }

        let chunk_frames = self.resampler.input_frames_next();
        let chunk_samples = chunk_frames * ch;
        self.pending_in.resize(chunk_samples, 0.0);

        let out_cap_frames = self.out_scratch.len() / ch;
        let indexing = Indexing::new().partial_len(partial_frames);
        let in_adapter = InterleavedSlice::new(&self.pending_in, ch, chunk_frames)
            .map_err(|e| AudioError::Dsp(format!("resampler flush input error: {e}")))?;
        let mut out_adapter = InterleavedSlice::new_mut(&mut self.out_scratch, ch, out_cap_frames)
            .map_err(|e| AudioError::Dsp(format!("resampler flush output error: {e}")))?;

        let (_read, written) = self
            .resampler
            .process_into_buffer(&in_adapter, &mut out_adapter, Some(&indexing))
            .map_err(|e| AudioError::Dsp(format!("resampler flush process error: {e}")))?;

        out.extend_from_slice(&self.out_scratch[..written * ch]);
        self.pending_in.clear();
        Ok(written)
    }
}

/// True causal polyphase minimum-phase FIR interpolator.
///
/// Stores `POLY_PHASES` normalized branches in reversed tap order (`[x[n-(K-1)], ..., x[n]]`)
/// for contiguous auto-vectorized dot products, with an exact `gcd`-reduced rational phase
/// accumulator and exact wraparound interpolation at `p == POLY_PHASES - 1`.
struct PolyphaseMinPhaseBackend {
    channels: usize,
    taps_per_phase: usize,
    /// Flat `[p * K + j]` storing `poly[p][K - 1 - j]` (normalized to unit DC gain per branch).
    rev_poly: Vec<f64>,
    /// Flat `[p * K + j]` storing `poly[p + 1][K - 1 - j] - poly[p][K - 1 - j]` for `p < L - 1`.
    rev_diff: Vec<f64>,
    /// Planar history buffers `[ch]`, always holding `K - 1` leading history samples.
    hist: Vec<Vec<f64>>,
    step_num: u64,
    step_den: u64,
    phase_num: u64,
    in_cursor: usize,
}

impl PolyphaseMinPhaseBackend {
    fn new(input_rate: u32, output_rate: u32, channels: usize, roll_off: FilterRollOff) -> Self {
        let (taps_per_phase, base_cutoff) = match roll_off {
            FilterRollOff::Steep => (48usize, 0.455),
            FilterRollOff::Gentle => (32usize, 0.40),
        };
        let ratio = (output_rate as f64 / input_rate as f64).min(1.0);
        let proto_len = POLY_PHASES * taps_per_phase;
        let fc = (base_cutoff * ratio) / POLY_PHASES as f64;

        let proto = design_linear_phase_sinc_windowed(proto_len, fc, roll_off);
        let h_min = design_minimum_phase_from_proto(&proto);

        // Decompose into POLY_PHASES normalized branches.
        let mut poly = vec![0.0f64; proto_len];
        for p in 0..POLY_PHASES {
            let mut sum = 0.0f64;
            for k in 0..taps_per_phase {
                let v = h_min[k * POLY_PHASES + p];
                poly[p * taps_per_phase + k] = v;
                sum += v;
            }
            if sum.abs() > 1e-12 {
                let inv = 1.0 / sum;
                for k in 0..taps_per_phase {
                    poly[p * taps_per_phase + k] *= inv;
                }
            }
        }

        // Store reversed for contiguous forward dot-products against `[x[n-(K-1)], ..., x[n]]`.
        let mut rev_poly = vec![0.0f64; proto_len];
        let mut rev_diff = vec![0.0f64; proto_len];
        for p in 0..POLY_PHASES {
            let row = p * taps_per_phase;
            let next_row = (p + 1) * taps_per_phase;
            for j in 0..taps_per_phase {
                let k = taps_per_phase - 1 - j;
                let cur = poly[row + k];
                rev_poly[row + j] = cur;
                if p + 1 < POLY_PHASES {
                    rev_diff[row + j] = poly[next_row + k] - cur;
                }
            }
        }

        let g = gcd_u64(input_rate as u64, output_rate as u64).max(1);
        let hist = vec![vec![0.0f64; taps_per_phase - 1]; channels];

        Self {
            channels,
            taps_per_phase,
            rev_poly,
            rev_diff,
            hist,
            step_num: input_rate as u64 / g,
            step_den: output_rate as u64 / g,
            phase_num: 0,
            in_cursor: 0,
        }
    }

    fn reset(&mut self) {
        let keep = self.taps_per_phase - 1;
        for h in &mut self.hist {
            h.clear();
            h.resize(keep, 0.0);
        }
        self.phase_num = 0;
        self.in_cursor = 0;
    }

    fn process_interleaved(&mut self, input: &[f64], out: &mut Vec<f64>) -> usize {
        let ch = self.channels;
        let k = self.taps_per_phase;
        let frames_in = input.len() / ch;
        if frames_in == 0 && self.hist[0].len() <= k - 1 + self.in_cursor {
            return 0;
        }

        for h in &mut self.hist {
            h.reserve(frames_in);
        }
        for frame in input.chunks_exact(ch) {
            for (c, &s) in frame.iter().enumerate() {
                self.hist[c].push(s);
            }
        }

        let total_avail = self.hist[0].len() - (k - 1);
        let est_out = ((total_avail.saturating_sub(self.in_cursor) as u128 * self.step_den as u128)
            / self.step_num.max(1) as u128) as usize
            + 4;
        out.reserve(est_out * ch);

        let inv_den = 1.0 / self.step_den as f64;
        let last_phase = POLY_PHASES - 1;
        let mut written = 0usize;

        while self.in_cursor < total_avail {
            let delta = self.phase_num as f64 * inv_den;
            let scaled = delta * POLY_PHASES as f64;
            let p = (scaled as usize).min(last_phase);
            let frac = scaled - p as f64;
            let start = self.in_cursor;

            // Exact wraparound interpolation between branch 255 at `n` and branch 0 at `n + 1`
            // requires 1 sample of lookahead (`start + 1 < total_avail`).
            if p == last_phase && frac >= 1e-12 {
                if start + 1 >= total_avail {
                    break;
                }
                let row0 = last_phase * k;
                let rp0 = &self.rev_poly[row0..row0 + k];
                let rp_next = &self.rev_poly[0..k];
                for hist_c in self.hist.iter().take(ch) {
                    let h0 = &hist_c[start..start + k];
                    let h1 = &hist_c[start + 1..start + 1 + k];
                    let mut v0 = 0.0f64;
                    let mut v1 = 0.0f64;
                    for j in 0..k {
                        v0 += h0[j] * rp0[j];
                        v1 += h1[j] * rp_next[j];
                    }
                    out.push(v0 + frac * (v1 - v0));
                }
            } else {
                let row = p * k;
                let rp = &self.rev_poly[row..row + k];
                if frac.abs() < 1e-12 {
                    for hist_c in self.hist.iter().take(ch) {
                        let hc = &hist_c[start..start + k];
                        let mut acc = 0.0f64;
                        for j in 0..k {
                            acc += hc[j] * rp[j];
                        }
                        out.push(acc);
                    }
                } else {
                    let rd = &self.rev_diff[row..row + k];
                    for hist_c in self.hist.iter().take(ch) {
                        let hc = &hist_c[start..start + k];
                        let mut acc = 0.0f64;
                        for j in 0..k {
                            acc += hc[j] * (rp[j] + frac * rd[j]);
                        }
                        out.push(acc);
                    }
                }
            }

            written += 1;
            self.phase_num += self.step_num;
            let adv = (self.phase_num / self.step_den) as usize;
            self.phase_num %= self.step_den;
            self.in_cursor += adv;
        }

        // Compact history: drop fully consumed input frames while preserving `K - 1` history
        // and any unconsumed lookahead sample needed by `p == POLY_PHASES - 1`.
        let drop_frames = self.in_cursor.min(total_avail);
        if drop_frames > 0 {
            for h in &mut self.hist {
                h.drain(..drop_frames);
            }
            self.in_cursor -= drop_frames;
        }

        written
    }

    fn flush(&mut self, out: &mut Vec<f64>) -> usize {
        let pad_frames = self.taps_per_phase + 1;
        let zeros = vec![0.0f64; pad_frames * self.channels];
        self.process_interleaved(&zeros, out)
    }
}

enum ResamplerBackend {
    LinearFft(Box<LinearFftBackend>),
    PolyphaseMinPhase(PolyphaseMinPhaseBackend),
}

/// Stateful dual-backend resampler supporting true Linear-Phase (`rubato::Fft`)
/// and true causal Polyphase Minimum-Phase FIR interpolation.
pub struct VesperResampler {
    backend: ResamplerBackend,
    input_rate: u32,
    output_rate: u32,
}

impl VesperResampler {
    /// Creates a new [`VesperResampler`] converting `input_rate` → `output_rate`.
    pub fn new(
        input_rate: u32,
        output_rate: u32,
        channels: usize,
        phase: FilterPhase,
        roll_off: FilterRollOff,
    ) -> Result<Self, AudioError> {
        if input_rate == 0 || output_rate == 0 || channels == 0 {
            return Err(AudioError::Dsp(
                "resampler rates and channels must be non-zero".to_owned(),
            ));
        }

        let backend = match phase {
            FilterPhase::LinearPhase => {
                ResamplerBackend::LinearFft(Box::new(LinearFftBackend::new(
                    input_rate,
                    output_rate,
                    channels,
                    roll_off,
                )?))
            }
            FilterPhase::MinimumPhase => {
                ResamplerBackend::PolyphaseMinPhase(PolyphaseMinPhaseBackend::new(
                    input_rate,
                    output_rate,
                    channels,
                    roll_off,
                ))
            }
        };

        Ok(Self {
            backend,
            input_rate,
            output_rate,
        })
    }

    /// Configured input sample rate.
    pub const fn input_rate(&self) -> u32 {
        self.input_rate
    }

    /// Configured output sample rate.
    pub const fn output_rate(&self) -> u32 {
        self.output_rate
    }

    /// Resets internal resampler state and clears buffered input frames.
    pub fn reset(&mut self) {
        match &mut self.backend {
            ResamplerBackend::LinearFft(b) => b.reset(),
            ResamplerBackend::PolyphaseMinPhase(b) => b.reset(),
        }
    }

    /// Feeds interleaved `f64` input samples and appends resampled output into `out`.
    /// Returns the number of output **frames** appended.
    pub fn process_interleaved(
        &mut self,
        input: &[f64],
        out: &mut Vec<f64>,
    ) -> Result<usize, AudioError> {
        match &mut self.backend {
            ResamplerBackend::LinearFft(b) => b.process_interleaved(input, out),
            ResamplerBackend::PolyphaseMinPhase(b) => Ok(b.process_interleaved(input, out)),
        }
    }

    /// Flushes any remaining partial/tail frames at track EOF into `out`.
    pub fn flush(&mut self, out: &mut Vec<f64>) -> Result<usize, AudioError> {
        match &mut self.backend {
            ResamplerBackend::LinearFft(b) => b.flush(out),
            ResamplerBackend::PolyphaseMinPhase(b) => Ok(b.flush(out)),
        }
    }

    /// Computes a standalone impulse response of length `taps` for testing/diagnostics.
    pub fn filter_phase_impulse(taps: usize, phase: FilterPhase, roll_off: FilterRollOff) -> Vec<f64> {
        let cutoff = match roll_off {
            FilterRollOff::Steep => 0.455,
            FilterRollOff::Gentle => 0.40,
        };
        let proto = design_linear_phase_sinc_windowed(taps, cutoff, roll_off);
        match phase {
            FilterPhase::LinearPhase => proto,
            FilterPhase::MinimumPhase => design_minimum_phase_from_proto(&proto),
        }
    }
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn design_linear_phase_sinc_windowed(
    taps: usize,
    norm_cutoff: f64,
    roll_off: FilterRollOff,
) -> Vec<f64> {
    let mut h = Vec::with_capacity(taps);
    let mid = (taps - 1) as f64 / 2.0;
    let denom = (taps - 1).max(1) as f64;
    let mut sum = 0.0f64;
    for i in 0..taps {
        let x = i as f64 - mid;
        let sinc = if x.abs() < 1e-12 {
            2.0 * norm_cutoff
        } else {
            (2.0 * PI * norm_cutoff * x).sin() / (PI * x)
        };
        let r = i as f64 / denom;
        let w = match roll_off {
            FilterRollOff::Steep => {
                // 4-term Blackman-Harris window (~-92 dB sidelobes).
                0.35875 - 0.48829 * (2.0 * PI * r).cos() + 0.14128 * (4.0 * PI * r).cos()
                    - 0.01168 * (6.0 * PI * r).cos()
            }
            FilterRollOff::Gentle => {
                // Hann window for gentler transition slope.
                0.5 - 0.5 * (2.0 * PI * r).cos()
            }
        };
        let v = sinc * w;
        sum += v;
        h.push(v);
    }
    if sum.abs() > 1e-12 {
        let inv = 1.0 / sum;
        for v in &mut h {
            *v *= inv;
        }
    }
    h
}

/// Converts a linear-phase FIR prototype into a causal minimum-phase FIR filter
/// using the real-cepstrum Hilbert-phase reconstruction method.
fn design_minimum_phase_from_proto(proto: &[f64]) -> Vec<f64> {
    let taps = proto.len();
    let fft_len = (taps * 4).max(2048).next_power_of_two();
    let mut planner = FftPlanner::<f64>::new();
    let fwd = planner.plan_fft_forward(fft_len);
    let inv = planner.plan_fft_inverse(fft_len);

    let mut spec = vec![Complex::new(0.0, 0.0); fft_len];
    for (i, &c) in proto.iter().enumerate() {
        spec[i].re = c;
    }
    fwd.process(&mut spec);

    // Log magnitude with floor to avoid -inf.
    for bin in &mut spec {
        let mag = bin.norm().max(1e-7);
        bin.re = mag.ln();
        bin.im = 0.0;
    }

    // Real cepstrum.
    inv.process(&mut spec);
    let scale = 1.0 / fft_len as f64;
    for bin in &mut spec {
        bin.re *= scale;
        bin.im = 0.0;
    }

    // Fold anti-causal cepstrum onto causal half to make minimum-phase.
    let half = fft_len / 2;
    for bin in spec.iter_mut().take(half).skip(1) {
        bin.re *= 2.0;
    }
    for bin in spec.iter_mut().skip(half + 1) {
        bin.re = 0.0;
    }

    // Back to frequency domain -> exponentiate complex cepstrum.
    fwd.process(&mut spec);
    for bin in &mut spec {
        let exp_re = bin.re.exp();
        bin.re = exp_re * bin.im.cos();
        bin.im = exp_re * bin.im.sin();
    }

    // Back to time domain and truncate to `taps`.
    inv.process(&mut spec);
    let mut min_h: Vec<f64> = spec.iter().take(taps).map(|c| c.re * scale).collect();
    let sum: f64 = min_h.iter().sum();
    if sum.abs() > 1e-12 {
        let inv_sum = 1.0 / sum;
        for v in &mut min_h {
            *v *= inv_sum;
        }
    }
    min_h
}
