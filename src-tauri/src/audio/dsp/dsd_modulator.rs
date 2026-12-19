//! High-order CRFB Sigma-Delta PCM → DSD modulator (`f64`).
//!
//! Supports 5th-order and 7th-order noise-shaping loops with anti-overload state clamping
//! targeting DSD64 (2.8224 MHz), DSD128 (5.6448 MHz), or DSD256 (11.2896 MHz).

use crate::audio::types::{PcmToDsdConfig, PcmToDsdOrder, PcmToDsdRate};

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
    input_rate_hz: u32,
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
        Some(Self {
            channels: ch,
            dsd_rate_hz,
            input_rate_hz: input_rate_hz.max(1),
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

    /// Modulates interleaved PCM `f64` frames into interleaved MSB-first DSD bytes (1 byte/ch/step).
    pub fn process_to_dsd_bytes(&mut self, pcm_interleaved: &[f64], out_bytes: &mut Vec<u8>) {
        out_bytes.clear();
        let ch = self.channels;
        let osr = (self.dsd_rate_hz / self.input_rate_hz).max(1) as usize;
        let inv_osr = 1.0 / osr as f64;

        for frame in pcm_interleaved.chunks_exact(ch) {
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

    /// Modulates interleaved PCM `f64` frames directly into 24-bit DoP v1.1 wire frames (`i32`).
    pub fn process_to_dop_i32(&mut self, pcm_interleaved: &[f64], out_dop: &mut Vec<i32>) {
        let mut raw_bytes = Vec::new();
        self.process_to_dsd_bytes(pcm_interleaved, &mut raw_bytes);
        let ch = self.channels;
        let byte_frames = raw_bytes.len() / ch;
        let dop_frames = byte_frames / 2;
        out_dop.clear();
        out_dop.reserve(dop_frames * ch);

        for f in 0..dop_frames {
            let marker: u32 = if self.dop_phase { 0xFA } else { 0x05 };
            self.dop_phase = !self.dop_phase;
            for c in 0..ch {
                let hi = raw_bytes[(f * 2) * ch + c] as u32;
                let lo = raw_bytes[(f * 2 + 1) * ch + c] as u32;
                let word = (marker << 16) | (hi << 8) | lo;
                let signed = if (word & 0x0080_0000) != 0 {
                    (word | 0xFF00_0000) as i32
                } else {
                    word as i32
                };
                out_dop.push(signed);
            }
        }
    }

    /// Resets integrator state after seeking.
    pub fn reset(&mut self) {
        for s in &mut self.states {
            s.reset();
        }
        self.prev_sample.fill(0.0);
        self.bit_acc.fill(0);
        self.bit_count = 0;
        self.dop_phase = false;
    }
}
