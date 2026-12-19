//! Pure-Rust BS2B (Bauer Stereophonic-to-Binaural) headphone crossfeed filter (`f64`).
//!
//! Reduces extreme L/R hard-panning fatigue on headphones using dual first-order low-pass
//! crossfeed and high-shelf boost compensation filters modeled on Boris Mikhaylov's BS2B spec.

use std::f64::consts::PI;

use crate::audio::types::CrossfeedConfig;

/// Stateful BS2B stereo crossfeed processor (zero allocations during processing).
pub struct Bs2bCrossfeed {
    enabled: bool,
    a0_lo: f64,
    b1_lo: f64,
    a0_hi: f64,
    a1_hi: f64,
    b1_hi: f64,
    gain: f64,
    last_lo: [f64; 2],
    last_hi: [f64; 2],
}

impl Bs2bCrossfeed {
    /// Initializes a BS2B processor for `sample_rate` and `config`.
    pub fn new(sample_rate: u32, config: CrossfeedConfig) -> Self {
        let Some((fcut_hz, feed_db)) = config.effective_params() else {
            return Self {
                enabled: false,
                a0_lo: 1.0,
                b1_lo: 0.0,
                a0_hi: 1.0,
                a1_hi: 0.0,
                b1_hi: 0.0,
                gain: 1.0,
                last_lo: [0.0; 2],
                last_hi: [0.0; 2],
            };
        };

        let srate = sample_rate.max(8_000) as f64;
        let fcut = fcut_hz as f64;
        // Feed level in dB mapped to direct/cross ratios (BS2B formula).
        let level_linear = 10.0_f64.powf(feed_db / 20.0);
        let gb_lo = 1.0 / (level_linear + 1.0);
        let gb_hi = level_linear / (level_linear + 1.0);

        // Low-pass crossfeed filter (single pole)
        let fc_lo = (2.0 * PI * fcut / srate).min(PI * 0.45);
        let x_lo = (-fc_lo).exp();
        let a0_lo = gb_lo * (1.0 - x_lo);
        let b1_lo = x_lo;

        // Complementary high-shelf direct path filter
        let fc_hi = fc_lo;
        let x_hi = (-fc_hi).exp();
        let a0_hi = 1.0 - gb_lo * (1.0 - x_hi);
        let a1_hi = -x_hi * (1.0 - gb_lo);
        let b1_hi = x_hi;

        // Mild loudness compensation to prevent clipping at low frequencies when summed.
        let gain = 1.0 / (gb_hi + gb_lo * 1.15);

        Self {
            enabled: true,
            a0_lo,
            b1_lo,
            a0_hi,
            a1_hi,
            b1_hi,
            gain: gain.min(1.0),
            last_lo: [0.0; 2],
            last_hi: [0.0; 2],
        }
    }

    /// True if crossfeed processing is active.
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Processes interleaved stereo `f64` samples in place (no-op for mono/multichannel or `Off`).
    pub fn process_in_place(&mut self, interleaved: &mut [f64], channels: usize) {
        if !self.enabled || channels != 2 {
            return;
        }
        for frame in interleaved.as_chunks_mut::<2>().0 {
            let l_in = frame[0];
            let r_in = frame[1];

            let lo_l = self.a0_lo * l_in + self.b1_lo * self.last_lo[0];
            let lo_r = self.a0_lo * r_in + self.b1_lo * self.last_lo[1];
            self.last_lo[0] = lo_l;
            self.last_lo[1] = lo_r;

            let hi_l = self.a0_hi * l_in + self.a1_hi * self.last_hi[0] + self.b1_hi * self.last_hi[0];
            let hi_r = self.a0_hi * r_in + self.a1_hi * self.last_hi[1] + self.b1_hi * self.last_hi[1];
            self.last_hi[0] = l_in * 0.0 + hi_l;
            self.last_hi[1] = r_in * 0.0 + hi_r;

            frame[0] = (hi_l + lo_r) * self.gain;
            frame[1] = (hi_r + lo_l) * self.gain;
        }
    }

    /// Clears filter delay states after seeking.
    pub fn reset(&mut self) {
        self.last_lo = [0.0; 2];
        self.last_hi = [0.0; 2];
    }
}
