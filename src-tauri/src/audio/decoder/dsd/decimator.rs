//! 3-stage cascaded polyphase / half-band FIR DSD-to-PCM decimator (`f64`).
//!
//! Stage 1: 8× Byte-LUT polyphase FIR (64-tap Kaiser window, β = 10.5) operating directly on
//!          MSB-first DSD bytes via precomputed `8 × 256` lookup tables (>100 dB stopband).
//! Stage 2: Cascaded 31-tap Blackman-Harris half-band 2× decimators bringing `dsd_rate / 8`
//!          down to `2 × target_rate_hz`.
//! Stage 3: 127-tap Kaiser selectable final low-pass 2× decimator (`24 / 30 / 50 kHz`)
//!          followed by SACD modulation gain compensation (`+0 / +6 dB`).

use std::f64::consts::PI;

use crate::audio::types::DsdPcmConfig;

const STAGE1_TAPS: usize = 64;
const STAGE1_BYTES: usize = STAGE1_TAPS / 8; // 8 bytes = 64 1-bit PDM samples
const HALFBAND_TAPS: usize = 31;
const STAGE3_TAPS: usize = 127;

/// Precomputed 8-byte × 256-value lookup table for Stage 1 DSD decimation.
struct ByteLutStage {
    /// `lut[byte_idx][byte_val]` = partial FIR sum for those 8 consecutive MSB-first DSD bits.
    lut: Vec<[f64; 256]>,
    history: Vec<Vec<u8>>, // per channel ring/shift buffer of `STAGE1_BYTES` MSB-first bytes
}

impl ByteLutStage {
    fn new(channels: usize, beta: f64, cutoff_norm: f64) -> Self {
        let coeffs = design_kaiser_lowpass(STAGE1_TAPS, cutoff_norm, beta);
        let mut lut = vec![[0.0f64; 256]; STAGE1_BYTES];
        for (bi, table) in lut.iter_mut().enumerate() {
            for (val, entry) in table.iter_mut().enumerate() {
                let mut sum = 0.0f64;
                for bit in 0..8 {
                    let s = if ((val >> (7 - bit)) & 1) != 0 {
                        1.0
                    } else {
                        -1.0
                    };
                    sum += s * coeffs[bi * 8 + bit];
                }
                *entry = sum;
            }
        }
        // Initialize history with DSD silence pattern `0x69` (alternating 1/0).
        let history = vec![vec![0x69u8; STAGE1_BYTES]; channels];
        Self { lut, history }
    }

    /// Consumes 1 MSB-first DSD byte (8 bits) for `channel` and returns 1 decimated `f64` sample.
    #[inline]
    fn process_byte(&mut self, channel: usize, byte: u8) -> f64 {
        let hist = &mut self.history[channel];
        hist.copy_within(1..STAGE1_BYTES, 0);
        hist[STAGE1_BYTES - 1] = byte;
        let mut acc = 0.0f64;
        for (i, &b) in hist.iter().enumerate() {
            acc += self.lut[i][b as usize];
        }
        acc
    }

    fn reset(&mut self) {
        for hist in &mut self.history {
            hist.fill(0x69u8);
        }
    }
}

/// Generic FIR stage (2× decimator when `decimate_2x` is true, or 1× low-pass when false).
struct FirDecim2Stage {
    coeffs: Vec<f64>,
    history: Vec<Vec<f64>>,
    phase: Vec<bool>, // alternates false/true when decimating 2×
    decimate_2x: bool,
}

impl FirDecim2Stage {
    fn new(channels: usize, coeffs: Vec<f64>, decimate_2x: bool) -> Self {
        let len = coeffs.len();
        Self {
            coeffs,
            history: vec![vec![0.0f64; len]; channels],
            phase: vec![false; channels],
            decimate_2x,
        }
    }

    /// Feeds 1 sample for `channel`; returns `Some(y)` on every output step.
    #[inline]
    fn push(&mut self, channel: usize, x: f64) -> Option<f64> {
        let hist = &mut self.history[channel];
        let len = hist.len();
        hist.copy_within(1..len, 0);
        hist[len - 1] = x;
        if self.decimate_2x {
            let emit = self.phase[channel];
            self.phase[channel] = !emit;
            if !emit {
                return None;
            }
        }
        let mut acc = 0.0f64;
        for (&s, &h) in hist.iter().zip(self.coeffs.iter()) {
            acc += s * h;
        }
        Some(acc)
    }

    fn reset(&mut self) {
        for hist in &mut self.history {
            hist.fill(0.0);
        }
        self.phase.fill(false);
    }
}

/// Multi-stage DSD-to-PCM decimator supporting DSD64/128/256/512.
pub struct MultiStageDsdDecimator {
    channels: usize,
    dsd_rate: u32,
    target_rate: u32,
    bytes_per_pcm_frame: usize,
    gain_linear: f64,
    stage1: ByteLutStage,
    halfbands: Vec<FirDecim2Stage>,
    stage3: FirDecim2Stage,
}

impl MultiStageDsdDecimator {
    /// Creates a 3-stage decimator for `dsd_rate` and user [`DsdPcmConfig`].
    pub fn new(dsd_rate: u32, channels: usize, config: DsdPcmConfig) -> Self {
        let ch = channels.max(1);
        let family_base = if dsd_rate.is_multiple_of(48_000) {
            48_000
        } else {
            44_100
        };
        let requested_target = match config.target_rate_hz {
            0..=100_000 => family_base * 2,   // 88.2 / 96 kHz
            100_001..=220_000 => family_base * 4, // 176.4 / 192 kHz
            _ => family_base * 8,             // 352.8 / 384 kHz
        };

        // Ensure total decimation factor is a power-of-2 >= 8 so stage divisions are exact.
        let raw_ratio = (dsd_rate / requested_target.max(1)).max(8);
        let total_decim = raw_ratio.next_power_of_two().min((dsd_rate / family_base).max(8));
        let target_rate = dsd_rate / total_decim;
        let bytes_per_pcm_frame = (total_decim / 8) as usize;

        // Stage 1: 8× decimation (cutoff at 0.055 normalized to keep audio passband flat < 0.01 dB).
        let stage1 = ByteLutStage::new(ch, 10.5, 0.055);

        // Stage 2: cascade half-band 2× stages until remaining decimation is <= 2 (handled by Stage 3).
        let mut remaining = total_decim / 8;
        let hb_coeffs = design_halfband_fir(HALFBAND_TAPS);
        let mut halfbands = Vec::new();
        while remaining > 2 {
            halfbands.push(FirDecim2Stage::new(ch, hb_coeffs.clone(), true));
            remaining /= 2;
        }

        // Stage 3: selectable final low-pass FIR (2× decimator when `remaining == 2`, 1× LPF when `remaining == 1`).
        let stage3_decim = remaining >= 2;
        let stage3_rate = if stage3_decim {
            (target_rate * 2).max(1) as f64
        } else {
            target_rate.max(1) as f64
        };
        let lpf_hz: f64 = match config.lowpass_hz {
            0..=26_000 => 24_000.0,
            26_001..=38_000 => 30_000.0,
            _ => 50_000.0,
        };
        let safe_lpf = lpf_hz.min(target_rate as f64 * 0.45);
        let cutoff_norm = (safe_lpf / stage3_rate).clamp(0.02, 0.45);
        let stage3_coeffs = design_kaiser_lowpass(STAGE3_TAPS, cutoff_norm, 9.5);
        let stage3 = FirDecim2Stage::new(ch, stage3_coeffs, stage3_decim);

        let gain_db = config.gain_db.clamp(0.0, 6.0);
        let gain_linear = 10.0_f64.powf(gain_db / 20.0);

        Self {
            channels: ch,
            dsd_rate,
            target_rate,
            bytes_per_pcm_frame,
            gain_linear,
            stage1,
            halfbands,
            stage3,
        }
    }

    /// Output PCM sample rate in Hz produced by this decimator.
    pub const fn output_sample_rate(&self) -> u32 {
        self.target_rate
    }

    /// Number of MSB-first DSD bytes consumed per channel per emitted PCM frame.
    pub const fn bytes_per_pcm_frame(&self) -> usize {
        self.bytes_per_pcm_frame
    }

    /// Original DSD bit rate in Hz.
    pub const fn dsd_rate(&self) -> u32 {
        self.dsd_rate
    }

    /// Decimates `bytes_per_pcm_frame` MSB-first DSD bytes for `channel` into 1 PCM `f64` sample.
    pub fn process_frame_channel(&mut self, channel: usize, msb_bytes: &[u8]) -> f64 {
        let mut out = 0.0f64;
        let ch = channel.min(self.channels - 1);
        for &b in msb_bytes {
            let mut s = self.stage1.process_byte(ch, b);
            let mut alive = true;
            for hb in &mut self.halfbands {
                match hb.push(ch, s) {
                    Some(y) => s = y,
                    None => {
                        alive = false;
                        break;
                    }
                }
            }
            if alive && let Some(final_y) = self.stage3.push(ch, s) {
                out = final_y * self.gain_linear;
            }
        }
        out.clamp(-1.0, 1.0)
    }

    /// Clears all internal delay lines after seeking.
    pub fn reset(&mut self) {
        self.stage1.reset();
        for hb in &mut self.halfbands {
            hb.reset();
        }
        self.stage3.reset();
    }
}

/// Designs a normalized Kaiser-windowed sinc low-pass FIR filter.
pub fn design_kaiser_lowpass(taps: usize, cutoff_norm: f64, beta: f64) -> Vec<f64> {
    let mut h = Vec::with_capacity(taps);
    let m = (taps - 1) as f64 / 2.0;
    let denom = bessel_i0(beta);
    let mut sum = 0.0f64;

    for i in 0..taps {
        let n = i as f64 - m;
        let sinc = if n.abs() < 1e-12 {
            2.0 * cutoff_norm
        } else {
            (2.0 * PI * cutoff_norm * n).sin() / (PI * n)
        };
        let ratio = if m > 0.0 { n / m } else { 0.0 };
        let arg = (1.0 - ratio * ratio).max(0.0).sqrt();
        let win = bessel_i0(beta * arg) / denom;
        let coeff = sinc * win;
        h.push(coeff);
        sum += coeff;
    }

    if sum.abs() > 1e-12 {
        for v in &mut h {
            *v /= sum;
        }
    }
    h
}

/// Designs a symmetric Blackman-Harris half-band FIR filter (exact zeros on odd offsets).
fn design_halfband_fir(taps: usize) -> Vec<f64> {
    let mut h = vec![0.0f64; taps];
    let center = taps / 2;
    let mut sum = 0.0f64;
    for (i, coeff) in h.iter_mut().enumerate() {
        let d = i as isize - center as isize;
        if d == 0 {
            *coeff = 0.5;
        } else if d % 2 == 0 {
            *coeff = 0.0;
        } else {
            let x = d as f64;
            let sinc = (PI * x * 0.5).sin() / (PI * x);
            let t = i as f64 / (taps - 1) as f64;
            let win = 0.35875 - 0.48829 * (2.0 * PI * t).cos()
                + 0.14128 * (4.0 * PI * t).cos()
                - 0.01168 * (6.0 * PI * t).cos();
            *coeff = sinc * win;
        }
        sum += *coeff;
    }
    if sum.abs() > 1e-12 {
        for v in &mut h {
            *v /= sum;
        }
    }
    h
}

/// Modified Bessel function of the first kind, order 0 (for Kaiser windowing).
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0f64;
    let mut term = 1.0f64;
    let half_x_sq = (x * 0.5) * (x * 0.5);
    for k in 1..40 {
        term *= half_x_sq / (k as f64 * k as f64);
        sum += term;
        if term < 1e-15 * sum {
            break;
        }
    }
    sum
}
