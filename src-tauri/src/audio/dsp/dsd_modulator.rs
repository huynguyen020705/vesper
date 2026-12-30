//! High-order CRFB Sigma-Delta PCM → DSD modulator (`f64`).
//!
//! Uses a high-precision windowed-sinc pre-upsampling stage (`VesperResampler` to 8× base rate,
//! `352.8 / 384 kHz`) before the final linear-interpolated 8×–32× step into 5th-order or
//! 7th-order noise-shaping loops with anti-overload state clamping, targeting DSD64 (2.8224 MHz),
//! DSD128 (5.6448 MHz), or DSD256 (11.2896 MHz).

use crate::audio::dsp::resampler::VesperResampler;
use crate::audio::types::{FilterPhase, FilterRollOff, PcmToDsdConfig, PcmToDsdOrder, PcmToDsdRate};

/// Per-channel CRFB integrator state.
#[derive(Clone)]
struct ModulatorChannel {
    state: [f64; 7],
    order: usize,
    coeffs: [f64; 7],
    feedback: [f64; 2], // gentle resonator feedback terms for NTF zeros
}

impl ModulatorChannel {
    fn new(order: PcmToDsdOrder) -> Self {
        match order {
            PcmToDsdOrder::Order5 => Self {
                state: [0.0; 7],
                order: 5,
                coeffs: [0.42, 0.31, 0.22, 0.14, 0.08, 0.0, 0.0],
                feedback: [0.00025, 0.00065],
            },
            PcmToDsdOrder::Order7 => Self {
                state: [0.0; 7],
                order: 7,
                coeffs: [0.38, 0.28, 0.20, 0.14, 0.09, 0.055, 0.032],
                feedback: [0.00018, 0.00052],
            },
        }
    }

    #[inline]
    fn tick(&mut self, input: f64) -> bool {
        // Scale down by 0.5 (-6 dB) to match standard SACD 50% modulation headroom.
        let x = (input * 0.5).clamp(-0.75, 0.75);
        let quant = if self.state[self.order - 1] >= 0.0 {
            1.0
        } else {
            -1.0
        };
        let err = x - quant;

        let s = &mut self.state;
        s[0] += err * self.coeffs[0];
        s[1] += s[0] * self.coeffs[1] - s[2] * self.feedback[0];
        s[2] += s[1] * self.coeffs[2];
        s[3] += s[2] * self.coeffs[3] - s[4] * self.feedback[1];
        s[4] += s[3] * self.coeffs[4];
        if self.order == 7 {
            s[5] += s[4] * self.coeffs[5];
            s[6] += s[5] * self.coeffs[6];
        }

        // Anti-overload state clamp prevents loop divergence on extreme transients.
        let limit = 4.0;
        let mut overloaded = false;
        for v in s.iter_mut().take(self.order) {
            if !v.is_finite() || v.abs() > limit {
                *v = v.clamp(-limit, limit);
                if !v.is_finite() {
                    overloaded = true;
                }
            }
        }
        if overloaded {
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
            states: (0..ch).map(|_| ModulatorChannel::new(config.order)).collect(),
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
