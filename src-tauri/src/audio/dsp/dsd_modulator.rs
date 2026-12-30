//! High-order CRFB Sigma-Delta PCM → DSD modulator (`f64`).
//!
//! Uses a high-precision windowed-sinc pre-upsampling stage (`VesperResampler` to 8× base rate,
//! `352.8 / 384 kHz`) before the final linear-interpolated 8×–32× step into 5th-order or
//! 7th-order noise-shaping loops with anti-overload state clamping, targeting DSD64 (2.8224 MHz),
//! DSD128 (5.6448 MHz), or DSD256 (11.2896 MHz).

use std::f64::consts::PI;

use crate::audio::dsp::resampler::VesperResampler;
use crate::audio::types::{FilterPhase, FilterRollOff, PcmToDsdConfig, PcmToDsdOrder, PcmToDsdRate};

/// Multiplies two ascending-power polynomials.
fn poly_mul(a: &[f64], b: &[f64]) -> Vec<f64> {
    let mut out = vec![0.0; a.len() + b.len() - 1];
    for (i, &av) in a.iter().enumerate() {
        for (j, &bv) in b.iter().enumerate() {
            out[i + j] += av * bv;
        }
    }
    out
}

/// Evaluates an ascending-power polynomial at complex point `(zr, zi)`.
fn poly_eval_complex(p: &[f64], zr: f64, zi: f64) -> (f64, f64) {
    let (mut rr, mut ri) = (0.0_f64, 0.0_f64);
    for &c in p.iter().rev() {
        let nr = rr * zr - ri * zi + c;
        let ni = rr * zi + ri * zr;
        rr = nr;
        ri = ni;
    }
    (rr, ri)
}

/// Builds the monic Butterworth high-pass denominator `D(z)` in ascending powers of `z`.
fn butterworth_hp_denom(order: usize, omega_a: f64) -> Vec<f64> {
    let mut d = vec![1.0_f64];
    for m in 0..order {
        let theta = PI * 0.5 + (2 * m + 1) as f64 * PI / (2 * order) as f64;
        // High-pass analog pole s = omega_a * e^(-j*theta) has Re(s) < 0.
        let sr = omega_a * theta.cos();
        let si = -omega_a * theta.sin();
        // Bilinear map z_m = (1 + s) / (1 - s).
        let nr = 1.0 + sr;
        let ni = si;
        let dr = 1.0 - sr;
        let di = -si;
        let denom = dr * dr + di * di;
        let zr = (nr * dr + ni * di) / denom;
        let zi = (ni * dr - nr * di) / denom;
        // Accumulate conjugate pairs cleanly (single real pole when order is odd and m == order / 2).
        if zi.abs() < 1e-12 {
            d = poly_mul(&d, &[-zr, 1.0]);
        } else if zi > 0.0 {
            let b0 = zr * zr + zi * zi;
            let b1 = -2.0 * zr;
            d = poly_mul(&d, &[b0, b1, 1.0]);
        }
    }
    d
}

/// Estimates out-of-band peak gain `H_inf = max |N(e^{jw}) / D(e^{jw})|`.
fn compute_obg(n_poly: &[f64], d_poly: &[f64]) -> f64 {
    let mut max_mag = 0.0_f64;
    let steps = 512usize;
    for i in 0..=steps {
        let w = PI * (i as f64) / (steps as f64);
        let (zr, zi) = (w.cos(), w.sin());
        let (nr, ni) = poly_eval_complex(n_poly, zr, zi);
        let (dr, di) = poly_eval_complex(d_poly, zr, zi);
        let n_mag = (nr * nr + ni * ni).sqrt();
        let d_mag = (dr * dr + di * di).sqrt().max(1e-15);
        let mag = n_mag / d_mag;
        if mag > max_mag {
            max_mag = mag;
        }
    }
    max_mag
}

/// Solves `A * x = b` via Gaussian elimination with partial pivoting (`N <= 7`).
fn solve_linear_system<const N: usize>(mut a: [[f64; N]; N], mut b: [f64; N]) -> [f64; N] {
    for col in 0..N {
        let mut pivot_row = col;
        let mut pivot_abs = a[col][col].abs();
        for (row, r_vals) in a.iter().enumerate().skip(col + 1) {
            if r_vals[col].abs() > pivot_abs {
                pivot_abs = r_vals[col].abs();
                pivot_row = row;
            }
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
            b.swap(col, pivot_row);
        }
        let piv = a[col][col];
        if piv.abs() < 1e-18 {
            continue;
        }
        for row in (col + 1)..N {
            let factor = a[row][col] / piv;
            b[row] -= factor * b[col];
            for k in col..N {
                a[row][k] -= factor * a[col][k];
            }
        }
    }
    let mut x = [0.0_f64; N];
    for row in (0..N).rev() {
        let mut sum = b[row];
        for col in (row + 1)..N {
            sum -= a[row][col] * x[col];
        }
        let piv = a[row][row];
        x[row] = if piv.abs() > 1e-18 { sum / piv } else { 0.0 };
    }
    x
}

/// Synthesizes Silva-Steensgaard unity-STF CRFF feedforward coefficients `a[0..order]`
/// and resonator feedback gains `g[0..num_resonators]` for the requested DSD rate.
fn design_crff_coeffs(order: PcmToDsdOrder, dsd_rate_hz: u32) -> ([f64; 7], [f64; 3]) {
    let fs = dsd_rate_hz.max(44_100) as f64;
    let mut g = [0.0_f64; 3];
    let mut a_out = [0.0_f64; 7];

    // Legendre-optimal in-band NTF notch frequencies inside [0, 20 kHz] + DC zero.
    let (n_order, notch_freqs, target_obg): (usize, &[f64], f64) = match order {
        PcmToDsdOrder::Order5 => (5, &[10_770.0, 18_124.0], 1.50),
        PcmToDsdOrder::Order7 => (7, &[8_117.0, 14_830.0, 18_982.0], 1.45),
    };

    let num_res = notch_freqs.len();
    let mut res_polys = Vec::with_capacity(num_res);
    let mut n_poly = vec![-1.0_f64, 1.0_f64]; // (z - 1)
    for (i, &fk) in notch_freqs.iter().enumerate() {
        let w = 2.0 * PI * fk / fs;
        let gk = 2.0 - 2.0 * w.cos();
        g[i] = gk;
        // (z - 1)^2 + gk * z = 1 + (gk - 2)z + z^2
        let r_poly = vec![1.0, gk - 2.0, 1.0];
        n_poly = poly_mul(&n_poly, &r_poly);
        res_polys.push(r_poly);
    }

    // Bisect analog Butterworth corner omega_a so H_inf matches target OBG (Lee's criterion).
    let mut lo = 1e-4_f64;
    let mut hi = 1.0_f64;
    for _ in 0..32 {
        let mid = 0.5 * (lo + hi);
        let d_mid = butterworth_hp_denom(n_order, mid);
        let obg = compute_obg(&n_poly, &d_mid);
        if obg < target_obg {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let d_poly = butterworth_hp_denom(n_order, 0.5 * (lo + hi));

    // Target polynomial A(z) = D(z) - N(z) (degree <= n_order - 1).
    let target: Vec<f64> = (0..n_order).map(|deg| d_poly[deg] - n_poly[deg]).collect();

    // Exact CRFF state numerator polynomials P_k(z) over common denominator N(z).
    // State 0: s0 += u                           => S0 = 1 / (z - 1) * U
    // Pair i:  s_a += s_prev - g_i * s_b
    //          s_b += s_a (uses updated s_a)     => S_a = (z - 1)/R_i * S_prev, S_b = z/R_i * S_prev
    if n_order == 5 {
        let r0 = &res_polys[0];
        let r1 = &res_polys[1];
        let zm1 = [ -1.0_f64, 1.0 ];
        let z = [0.0_f64, 1.0];
        let p = [
            poly_mul(r0, r1),
            poly_mul(&zm1, r1),
            poly_mul(&z, r1),
            poly_mul(&z, &zm1),
            poly_mul(&z, &z),
        ];
        let mut mat = [[0.0_f64; 5]; 5];
        let mut rhs = [0.0_f64; 5];
        for deg in 0..5 {
            rhs[deg] = target[deg];
            for col in 0..5 {
                mat[deg][col] = *p[col].get(deg).unwrap_or(&0.0);
            }
        }
        let solved = solve_linear_system(mat, rhs);
        a_out[..5].copy_from_slice(&solved);
    } else {
        let r0 = &res_polys[0];
        let r1 = &res_polys[1];
        let r2 = &res_polys[2];
        let zm1 = [-1.0_f64, 1.0];
        let z = [0.0_f64, 1.0];
        let z2 = poly_mul(&z, &z);
        let r1r2 = poly_mul(r1, r2);
        let p = [
            poly_mul(r0, &r1r2),
            poly_mul(&zm1, &r1r2),
            poly_mul(&z, &r1r2),
            poly_mul(&poly_mul(&z, &zm1), r2),
            poly_mul(&z2, r2),
            poly_mul(&z2, &zm1),
            poly_mul(&z2, &z),
        ];
        let mut mat = [[0.0_f64; 7]; 7];
        let mut rhs = [0.0_f64; 7];
        for deg in 0..7 {
            rhs[deg] = target[deg];
            for col in 0..7 {
                mat[deg][col] = *p[col].get(deg).unwrap_or(&0.0);
            }
        }
        let solved = solve_linear_system(mat, rhs);
        a_out.copy_from_slice(&solved);
    }

    (a_out, g)
}

/// Per-channel Silva-Steensgaard unity-STF CRFF Sigma-Delta state.
#[derive(Clone)]
struct ModulatorChannel {
    state: [f64; 7],
    order: usize,
    a: [f64; 7],
    g: [f64; 3],
}

impl ModulatorChannel {
    fn new(order: PcmToDsdOrder, dsd_rate_hz: u32) -> Self {
        let (a, g) = design_crff_coeffs(order, dsd_rate_hz);
        Self {
            state: [0.0; 7],
            order: match order {
                PcmToDsdOrder::Order5 => 5,
                PcmToDsdOrder::Order7 => 7,
            },
            a,
            g,
        }
    }

    #[inline]
    fn tick(&mut self, input: f64) -> bool {
        // Scale down by 0.5 (-6 dB) to match standard SACD 50% modulation headroom.
        let x = (input * 0.5).clamp(-0.62, 0.62);
        let mut v = x;
        for k in 0..self.order {
            v += self.a[k] * self.state[k];
        }
        let quant = if v >= 0.0 { 1.0 } else { -1.0 };
        let u = x - quant;

        let s = &mut self.state;
        let s0_prev = s[0];
        let s2_prev = s[2];
        let s4_prev = s[4];

        s[0] += u;
        s[1] += s0_prev - self.g[0] * s2_prev;
        s[2] += s[1];
        s[3] += s2_prev - self.g[1] * s4_prev;
        s[4] += s[3];
        if self.order == 7 {
            s[5] += s4_prev - self.g[2] * s[6];
            s[6] += s[5];
        }

        // Anti-overload protection prevents divergence on extreme transients or invalid inputs.
        // Note: unscaled unit-gain CRFF states at 2.8–11.3 MHz have large low-frequency magnitude
        // (`|s_k| ~ 1/w^k`) while the quantizer input `v` remains O(1) in stable operation.
        let mut reset_needed = !v.is_finite() || v.abs() > 24.0;
        if !reset_needed {
            for val in s.iter().take(self.order) {
                if !val.is_finite() || val.abs() > 1e6 {
                    reset_needed = true;
                    break;
                }
            }
        }
        if reset_needed {
            s.fill(0.0);
        }

        quant > 0.0
    }

    fn reset(&mut self) {
        self.state.fill(0.0);
    }
}

/// Real-time PCM → DSD Sigma-Delta modulator outputting MSB-first DSD bytes or DoP v1.1 frames.
pub struct SigmaDeltaModulator {
    channels: usize,
    dsd_rate_hz: u32,
    mod_input_rate_hz: u32,
    pre_resampler: Option<VesperResampler>,
    pre_scratch: Vec<f64>,
    raw_bytes_scratch: Vec<u8>,
    /// Carries any trailing single DSD byte-frame between DoP chunks (2 bytes/ch/DoP frame).
    dop_carry: Vec<u8>,
    states: Vec<ModulatorChannel>,
    prev_sample: Vec<f64>,
    dop_phase: bool,
    bit_acc: Vec<u8>,
    bit_count: usize,
}

impl SigmaDeltaModulator {
    /// Returns the native DSD bit rate in Hz for the chosen [`PcmToDsdRate`] and family.
    pub const fn target_dsd_rate_hz(rate: PcmToDsdRate, input_rate_hz: u32) -> Option<u32> {
        let base = if input_rate_hz.is_multiple_of(48_000) {
            48_000
        } else {
            44_100
        };
        match rate {
            PcmToDsdRate::Off => None,
            PcmToDsdRate::Dsd64 => Some(base * 64),
            PcmToDsdRate::Dsd128 => Some(base * 128),
            PcmToDsdRate::Dsd256 => Some(base * 256),
        }
    }

    /// Creates a new modulator for `input_rate_hz`, `channels`, and `config`.
    pub fn new(input_rate_hz: u32, channels: usize, config: PcmToDsdConfig) -> Option<Self> {
        let dsd_rate_hz = Self::target_dsd_rate_hz(config.rate, input_rate_hz)?;
        let ch = channels.max(1);
        let base = if input_rate_hz.is_multiple_of(48_000) {
            48_000
        } else {
            44_100
        };
        let pre_target_rate = base * 8; // 352.8 kHz or 384 kHz sinc pre-upsample stage
        let (pre_resampler, mod_input_rate_hz) = if input_rate_hz < pre_target_rate {
            match VesperResampler::new(
                input_rate_hz.max(1),
                pre_target_rate,
                ch,
                FilterPhase::LinearPhase,
                FilterRollOff::Steep,
            ) {
                Ok(r) => (Some(r), pre_target_rate),
                Err(_) => (None, input_rate_hz.max(1)),
            }
        } else {
            (None, input_rate_hz.max(1))
        };

        Some(Self {
            channels: ch,
            dsd_rate_hz,
            mod_input_rate_hz,
            pre_resampler,
            pre_scratch: Vec::new(),
            raw_bytes_scratch: Vec::new(),
            dop_carry: Vec::new(),
            states: (0..ch)
                .map(|_| ModulatorChannel::new(config.order, dsd_rate_hz))
                .collect(),
            prev_sample: vec![0.0; ch],
            dop_phase: false,
            bit_acc: vec![0u8; ch],
            bit_count: 0,
        })
    }

    /// Target 1-bit DSD rate in Hz.
    pub const fn dsd_rate_hz(&self) -> u32 {
        self.dsd_rate_hz
    }

    /// Effective PCM rate feeding the final linear-interpolated Sigma-Delta loop.
    pub const fn pre_upsampled_rate_hz(&self) -> u32 {
        self.mod_input_rate_hz
    }

    /// Runs the sinc pre-upsampler (when enabled) and exposes the high-rate PCM slice.
    fn modulate_pcm_slice(&mut self, pcm_high_rate: &[f64], out_bytes: &mut Vec<u8>) {
        let ch = self.channels;
        let osr = (self.dsd_rate_hz / self.mod_input_rate_hz).max(1) as usize;
        let inv_osr = 1.0 / osr as f64;

        for frame in pcm_high_rate.chunks_exact(ch) {
            for step in 0..osr {
                let frac = (step + 1) as f64 * inv_osr;
                for (c, &x_curr) in frame.iter().enumerate() {
                    let x_prev = self.prev_sample[c];
                    let x = x_prev + (x_curr - x_prev) * frac;
                    let bit = self.states[c].tick(x) as u8;
                    self.bit_acc[c] = (self.bit_acc[c] << 1) | bit;
                }
                self.bit_count += 1;
                if self.bit_count == 8 {
                    out_bytes.extend_from_slice(&self.bit_acc);
                    self.bit_acc.fill(0);
                    self.bit_count = 0;
                }
            }
            self.prev_sample.copy_from_slice(frame);
        }
    }

    /// Modulates interleaved PCM `f64` frames into interleaved MSB-first DSD bytes (1 byte/ch/step).
    pub fn process_to_dsd_bytes(&mut self, pcm_interleaved: &[f64], out_bytes: &mut Vec<u8>) {
        out_bytes.clear();
        if let Some(mut resampler) = self.pre_resampler.take() {
            let mut scratch = std::mem::take(&mut self.pre_scratch);
            scratch.clear();
            let _ = resampler.process_interleaved(pcm_interleaved, &mut scratch);
            self.modulate_pcm_slice(&scratch, out_bytes);
            self.pre_scratch = scratch;
            self.pre_resampler = Some(resampler);
        } else {
            self.modulate_pcm_slice(pcm_interleaved, out_bytes);
        }
    }

    /// Flushes any remaining frames buffered in the sinc pre-upsampler into MSB-first DSD bytes.
    pub fn flush_to_dsd_bytes(&mut self, out_bytes: &mut Vec<u8>) {
        out_bytes.clear();
        if let Some(mut resampler) = self.pre_resampler.take() {
            let mut scratch = std::mem::take(&mut self.pre_scratch);
            scratch.clear();
            let _ = resampler.flush(&mut scratch);
            if !scratch.is_empty() {
                self.modulate_pcm_slice(&scratch, out_bytes);
            }
            self.pre_scratch = scratch;
            self.pre_resampler = Some(resampler);
        }
    }

    fn pack_raw_bytes_to_dop(&mut self, out_dop: &mut Vec<i32>) {
        let ch = self.channels;
        let combined_len = self.dop_carry.len() + self.raw_bytes_scratch.len();
        let total_byte_frames = combined_len / ch;
        let dop_frames = total_byte_frames / 2;
        let bytes_needed = dop_frames * 2 * ch;
        out_dop.clear();
        if dop_frames == 0 {
            self.dop_carry.extend_from_slice(&self.raw_bytes_scratch);
            return;
        }
        out_dop.reserve(dop_frames * ch);

        let carry_len = self.dop_carry.len();
        let get_byte = |idx: usize| -> u8 {
            if idx < carry_len {
                self.dop_carry[idx]
            } else {
                self.raw_bytes_scratch[idx - carry_len]
            }
        };

        for f in 0..dop_frames {
            let marker: u32 = if self.dop_phase { 0xFA } else { 0x05 };
            self.dop_phase = !self.dop_phase;
            for c in 0..ch {
                let hi = get_byte((f * 2) * ch + c) as u32;
                let lo = get_byte((f * 2 + 1) * ch + c) as u32;
                let word = (marker << 16) | (hi << 8) | lo;
                let signed = if (word & 0x0080_0000) != 0 {
                    (word | 0xFF00_0000) as i32
                } else {
                    word as i32
                };
                out_dop.push(signed);
            }
        }

        // Preserve any leftover trailing single DSD byte-frame for the next chunk.
        let mut next_carry = Vec::with_capacity(combined_len - bytes_needed);
        for idx in bytes_needed..combined_len {
            next_carry.push(get_byte(idx));
        }
        self.dop_carry = next_carry;
    }

    /// Modulates interleaved PCM `f64` frames directly into 24-bit DoP v1.1 wire frames (`i32`).
    pub fn process_to_dop_i32(&mut self, pcm_interleaved: &[f64], out_dop: &mut Vec<i32>) {
        let mut raw = std::mem::take(&mut self.raw_bytes_scratch);
        self.process_to_dsd_bytes(pcm_interleaved, &mut raw);
        self.raw_bytes_scratch = raw;
        self.pack_raw_bytes_to_dop(out_dop);
    }

    /// Flushes any buffered pre-upsampler tail frames into 24-bit DoP v1.1 wire frames (`i32`).
    pub fn flush_to_dop_i32(&mut self, out_dop: &mut Vec<i32>) {
        let mut raw = std::mem::take(&mut self.raw_bytes_scratch);
        self.flush_to_dsd_bytes(&mut raw);
        self.raw_bytes_scratch = raw;
        self.pack_raw_bytes_to_dop(out_dop);
    }

    /// Resets pre-upsampler and integrator state after seeking.
    pub fn reset(&mut self) {
        if let Some(r) = &mut self.pre_resampler {
            r.reset();
        }
        self.pre_scratch.clear();
        self.raw_bytes_scratch.clear();
        self.dop_carry.clear();
        for s in &mut self.states {
            s.reset();
        }
        self.prev_sample.fill(0.0);
        self.bit_acc.fill(0);
        self.bit_count = 0;
        self.dop_phase = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn dsd_bytes_to_bipolar(bytes: &[u8]) -> Vec<f64> {
        let mut out = Vec::with_capacity(bytes.len() * 8);
        for &b in bytes {
            for bit in (0..8).rev() {
                out.push(if ((b >> bit) & 1) == 1 { 1.0 } else { -1.0 });
            }
        }
        out
    }

    fn dft_power_db(samples: &[f64], fs: f64, freq_hz: f64) -> f64 {
        let n = samples.len();
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        for (i, &x) in samples.iter().enumerate() {
            let w = 0.5 - 0.5 * (2.0 * PI * i as f64 / (n - 1).max(1) as f64).cos();
            let ang = 2.0 * PI * freq_hz * i as f64 / fs;
            re += x * w * ang.cos();
            im -= x * w * ang.sin();
        }
        let mag = (re * re + im * im).sqrt().max(1e-18);
        20.0 * mag.log10()
    }

    #[test]
    fn sinc_pre_upsample_strongly_rejects_ultrasonic_image() {
        // Modulate a 10 kHz sine from 44.1 kHz to DSD64 (2.8224 MHz).
        // Pure linear interpolation leaves a large image around Fs - 10 kHz = 34.1 kHz (~-21 dB).
        // With the 8x sinc pre-upsampler (352.8 kHz), that 34.1 kHz image must be deeply suppressed.
        let fs_in = 44_100.0;
        let f_tone = 10_000.0;
        let frames = 4096usize;
        let input: Vec<f64> = (0..frames)
            .map(|i| 0.5 * (2.0 * PI * f_tone * i as f64 / fs_in).sin())
            .collect();

        let mut mod_sinc = SigmaDeltaModulator::new(
            44_100,
            1,
            PcmToDsdConfig {
                rate: PcmToDsdRate::Dsd64,
                order: PcmToDsdOrder::Order5,
            },
        )
        .expect("sinc modulator");
        assert_eq!(mod_sinc.pre_upsampled_rate_hz(), 352_800);

        let mut bytes_sinc = Vec::new();
        let mut tail = Vec::new();
        mod_sinc.process_to_dsd_bytes(&input, &mut bytes_sinc);
        mod_sinc.flush_to_dsd_bytes(&mut tail);
        bytes_sinc.extend_from_slice(&tail);

        // Compare against pure linear interpolation baseline (pre_resampler bypassed).
        let mut mod_lin = SigmaDeltaModulator::new(
            44_100,
            1,
            PcmToDsdConfig {
                rate: PcmToDsdRate::Dsd64,
                order: PcmToDsdOrder::Order5,
            },
        )
        .expect("lin modulator");
        mod_lin.pre_resampler = None;
        mod_lin.mod_input_rate_hz = 44_100;
        let mut bytes_lin = Vec::new();
        mod_lin.process_to_dsd_bytes(&input, &mut bytes_lin);

        let skip = 32_768usize;
        let win = 131_072usize;
        let dsd_fs = 2_822_400.0;
        let sig_sinc = dsd_bytes_to_bipolar(&bytes_sinc);
        let sig_lin = dsd_bytes_to_bipolar(&bytes_lin);

        let s_sinc = &sig_sinc[skip..skip + win];
        let s_lin = &sig_lin[skip..skip + win];

        let img_rej_sinc = dft_power_db(s_sinc, dsd_fs, f_tone) - dft_power_db(s_sinc, dsd_fs, 34_100.0);
        let img_rej_lin = dft_power_db(s_lin, dsd_fs, f_tone) - dft_power_db(s_lin, dsd_fs, 34_100.0);

        // Verify the 8x sinc pre-upsampler itself suppresses the 34.1 kHz image deeply before
        // Sigma-Delta ultrasonic noise shaping kicks in above ~25 kHz.
        let mut pre_check = VesperResampler::new(
            44_100,
            352_800,
            1,
            FilterPhase::LinearPhase,
            FilterRollOff::Steep,
        )
        .expect("pre resampler");
        let mut pre_out = Vec::new();
        pre_check.process_interleaved(&input, &mut pre_out).expect("process");
        pre_check.flush(&mut pre_out).expect("flush");
        let p_win = &pre_out[4096..pre_out.len() - 4096];
        let pre_img_rej =
            dft_power_db(p_win, 352_800.0, f_tone) - dft_power_db(p_win, 352_800.0, 34_100.0);

        assert!(
            pre_img_rej > 100.0,
            "expected >100 dB pre-upsample image rejection, got {pre_img_rej:.1} dB"
        );
        assert!(
            img_rej_sinc > img_rej_lin + 30.0 && img_rej_sinc > 35.0,
            "expected sinc pre-upsampler to beat linear significantly: sinc={img_rej_sinc:.1} dB vs lin={img_rej_lin:.1} dB"
        );
    }

    fn measure_in_band_snr_db(
        order: PcmToDsdOrder,
        dsd_rate: PcmToDsdRate,
        amp: f64,
        fft_len: usize,
    ) -> f64 {
        use rustfft::{num_complex::Complex, FftPlanner};

        let dsd_fs = SigmaDeltaModulator::target_dsd_rate_hz(dsd_rate, 44_100).unwrap();
        let mut ch = ModulatorChannel::new(order, dsd_fs);

        // Coherent tone bin near 1 kHz so a 4-term Blackman-Harris window yields >92 dB sidelobe suppression
        // without spectral leakage into the 20 Hz - 20 kHz audio band.
        let target_bin = ((1000.0 / dsd_fs as f64) * fft_len as f64).round() as usize;
        let f_tone = (target_bin as f64 * dsd_fs as f64) / fft_len as f64;
        let settle = 16_384usize;
        for i in 0..settle {
            let x = amp * (2.0 * PI * f_tone * (i as f64) / dsd_fs as f64).sin();
            let _ = ch.tick(x);
        }

        let mut buf = Vec::<Complex<f64>>::with_capacity(fft_len);
        let n_m1 = (fft_len - 1) as f64;
        for i in 0..fft_len {
            let x = amp * (2.0 * PI * f_tone * ((settle + i) as f64) / dsd_fs as f64).sin();
            let bit = if ch.tick(x) { 1.0 } else { -1.0 };
            let phase = 2.0 * PI * i as f64 / n_m1;
            let w = 0.35875 - 0.48829 * phase.cos() + 0.14128 * (2.0 * phase).cos()
                - 0.01168 * (3.0 * phase).cos();
            buf.push(Complex::new(bit * w, 0.0));
        }

        for val in ch.state.iter().take(ch.order) {
            assert!(val.is_finite(), "modulator state non-finite for {order:?} {dsd_rate:?} amp={amp}");
        }

        let mut planner = FftPlanner::<f64>::new();
        let fft = planner.plan_fft_forward(fft_len);
        fft.process(&mut buf);

        let bin_lo = ((20.0 / dsd_fs as f64) * fft_len as f64).ceil() as usize;
        let bin_hi = ((20_000.0 / dsd_fs as f64) * fft_len as f64).floor() as usize;
        let mut sig_pow = 0.0_f64;
        let mut noise_pow = 0.0_f64;
        for (k, c) in buf.iter().enumerate().take(bin_hi + 1).skip(bin_lo) {
            let p = c.re * c.re + c.im * c.im;
            if k.abs_diff(target_bin) <= 4 {
                sig_pow += p;
            } else {
                noise_pow += p;
            }
        }
        10.0 * (sig_pow / noise_pow.max(1e-30)).log10()
    }

    #[test]
    fn in_band_snr_and_thdn_dsd64_dsd128_and_minus3dbfs_stability() {
        let snr_64_5 = measure_in_band_snr_db(PcmToDsdOrder::Order5, PcmToDsdRate::Dsd64, 0.5, 262_144);
        let snr_64_7 = measure_in_band_snr_db(PcmToDsdOrder::Order7, PcmToDsdRate::Dsd64, 0.5, 262_144);
        let snr_128_5 = measure_in_band_snr_db(PcmToDsdOrder::Order5, PcmToDsdRate::Dsd128, 0.5, 524_288);
        let snr_128_7 = measure_in_band_snr_db(PcmToDsdOrder::Order7, PcmToDsdRate::Dsd128, 0.5, 524_288);

        let m3_amp = std::f64::consts::FRAC_1_SQRT_2;
        let snr_64_5_m3 = measure_in_band_snr_db(PcmToDsdOrder::Order5, PcmToDsdRate::Dsd64, m3_amp, 262_144);
        let snr_64_7_m3 = measure_in_band_snr_db(PcmToDsdOrder::Order7, PcmToDsdRate::Dsd64, m3_amp, 262_144);
        let snr_128_5_m3 = measure_in_band_snr_db(PcmToDsdOrder::Order5, PcmToDsdRate::Dsd128, m3_amp, 524_288);
        let snr_128_7_m3 = measure_in_band_snr_db(PcmToDsdOrder::Order7, PcmToDsdRate::Dsd128, m3_amp, 524_288);

        println!(
            "CRFF Sigma-Delta in-band SNR/THD+N (20Hz-20kHz): \
             DSD64 -6dBFS O5={snr_64_5:.2}dB O7={snr_64_7:.2}dB | \
             DSD128 -6dBFS O5={snr_128_5:.2}dB O7={snr_128_7:.2}dB | \
             DSD64 -3dBFS O5={snr_64_5_m3:.2}dB O7={snr_64_7_m3:.2}dB | \
             DSD128 -3dBFS O5={snr_128_5_m3:.2}dB O7={snr_128_7_m3:.2}dB"
        );

        assert!(snr_64_5 >= 100.0, "DSD64 O5 -6dBFS SNR too low: {snr_64_5:.2} dB");
        assert!(snr_64_7 >= 100.0, "DSD64 O7 -6dBFS SNR too low: {snr_64_7:.2} dB");
        assert!(snr_128_5 >= 110.0, "DSD128 O5 -6dBFS SNR too low: {snr_128_5:.2} dB");
        assert!(snr_128_7 >= 110.0, "DSD128 O7 -6dBFS SNR too low: {snr_128_7:.2} dB");
        assert!(snr_64_5_m3 >= 100.0, "DSD64 O5 -3dBFS SNR too low: {snr_64_5_m3:.2} dB");
        assert!(snr_64_7_m3 >= 100.0, "DSD64 O7 -3dBFS SNR too low: {snr_64_7_m3:.2} dB");
        assert!(snr_128_5_m3 >= 100.0, "DSD128 O5 -3dBFS SNR too low: {snr_128_5_m3:.2} dB");
        assert!(snr_128_7_m3 >= 100.0, "DSD128 O7 -3dBFS SNR too low: {snr_128_7_m3:.2} dB");
    }

    #[test]
    fn dsd64_128_256_stability_and_dop_chunk_continuity() {
        let frames = 2048usize;
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = 0.7 * (2.0 * PI * 997.0 * i as f64 / 48_000.0).sin();
            pcm.push(v);
            pcm.push(-v);
        }

        for rate in [PcmToDsdRate::Dsd64, PcmToDsdRate::Dsd128, PcmToDsdRate::Dsd256] {
            let mut m = SigmaDeltaModulator::new(
                48_000,
                2,
                PcmToDsdConfig {
                    rate,
                    order: PcmToDsdOrder::Order7,
                },
            )
            .expect("modulator");
            let mut dop_all = Vec::new();
            let mut chunk = Vec::new();
            for part in pcm.chunks(502) {
                m.process_to_dop_i32(part, &mut chunk);
                dop_all.extend_from_slice(&chunk);
            }
            m.flush_to_dop_i32(&mut chunk);
            dop_all.extend_from_slice(&chunk);
            assert!(!dop_all.is_empty(), "empty DoP output for {rate:?}");

            // Every DoP frame must alternate 0x05 / 0xFA markers without dropping phase across chunks.
            let dop_frames = dop_all.len() / 2;
            for f in 0..dop_frames {
                let expected = if f % 2 == 0 { 0x05 } else { 0xFA };
                let ml = ((dop_all[f * 2] as u32) >> 16) & 0xFF;
                let mr = ((dop_all[f * 2 + 1] as u32) >> 16) & 0xFF;
                assert_eq!(ml, expected, "L marker mismatch at frame {f} for {rate:?}");
                assert_eq!(mr, expected, "R marker mismatch at frame {f} for {rate:?}");
            }
        }
    }
}
