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
    last_in: [f64; 2],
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
                last_in: [0.0; 2],
                last_hi: [0.0; 2],
            };
        };

        let srate = sample_rate.max(8_000) as f64;
        let fcut = fcut_hz as f64;
        // Feed level in dB mapped to direct/cross ratios (BS2B formula: H_hi(z) = 1 - H_lo(z)).
        // At DC, |H_hi(1)| / |H_lo(1)| = (1 - gb_lo) / gb_lo = level_linear = 10^(feed_db / 20),
        // and for identical L == R mono signals, H_hi(z) + H_lo(z) == 1.0 (exact flat unity).
        let level_linear = 10.0_f64.powf(feed_db / 20.0);
        let gb_lo = 1.0 / (level_linear + 1.0);

        // Low-pass crossfeed filter (single pole): y[n] = a0_lo * x[n] + b1_lo * y[n-1]
        let fc_lo = (2.0 * PI * fcut / srate).min(PI * 0.45);
        let x_lo = (-fc_lo).exp();
        let a0_lo = gb_lo * (1.0 - x_lo);
        let b1_lo = x_lo;

        // Exact complementary high-shelf direct path filter: H_hi(z) = 1 - H_lo(z)
        // y[n] = (1 - a0_lo) * x[n] - x_lo * x[n-1] + x_lo * y[n-1]
        let a0_hi = 1.0 - a0_lo;
        let a1_hi = -x_lo;
        let b1_hi = x_lo;

        Self {
            enabled: true,
            a0_lo,
            b1_lo,
            a0_hi,
            a1_hi,
            b1_hi,
            gain: 1.0,
            last_lo: [0.0; 2],
            last_in: [0.0; 2],
            last_hi: [0.0; 2],
        }
    }

    /// Updates BS2B parameters live, preserving delay states when staying enabled.
    pub fn update(&mut self, sample_rate: u32, config: CrossfeedConfig) {
        let was_enabled = self.enabled;
        let fresh = Self::new(sample_rate, config);
        self.enabled = fresh.enabled;
        self.a0_lo = fresh.a0_lo;
        self.b1_lo = fresh.b1_lo;
        self.a0_hi = fresh.a0_hi;
        self.a1_hi = fresh.a1_hi;
        self.b1_hi = fresh.b1_hi;
        self.gain = fresh.gain;
        if was_enabled != self.enabled {
            self.reset();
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

            let hi_l = self.a0_hi * l_in + self.a1_hi * self.last_in[0] + self.b1_hi * self.last_hi[0];
            let hi_r = self.a0_hi * r_in + self.a1_hi * self.last_in[1] + self.b1_hi * self.last_hi[1];
            self.last_in = [l_in, r_in];
            self.last_hi = [hi_l, hi_r];

            frame[0] = (hi_l + lo_r) * self.gain;
            frame[1] = (hi_r + lo_l) * self.gain;
        }
    }

    /// Clears filter delay states after seeking.
    pub fn reset(&mut self) {
        self.last_lo = [0.0; 2];
        self.last_in = [0.0; 2];
        self.last_hi = [0.0; 2];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::types::CrossfeedPreset;

    fn left_only_sine(sr: u32, frames: usize, freq_hz: f64) -> Vec<f64> {
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let l = 0.5 * (2.0 * PI * freq_hz * i as f64 / sr as f64).sin();
            out.push(l);
            out.push(0.0);
        }
        out
    }

    fn right_rms_after(buf: &[f64], skip_frames: usize) -> f64 {
        let mut sum = 0.0_f64;
        let mut count = 0usize;
        for frame in buf.as_chunks::<2>().0.iter().skip(skip_frames) {
            sum += frame[1] * frame[1];
            count += 1;
        }
        (sum / count.max(1) as f64).sqrt()
    }

    #[test]
    fn off_and_non_stereo_are_bit_exact_noop() {
        let original = vec![0.1, -0.2, 0.3, -0.4, 0.5, -0.6];
        let mut off_cf = Bs2bCrossfeed::new(48_000, CrossfeedConfig::default());
        assert!(!off_cf.is_enabled());
        let mut buf = original.clone();
        off_cf.process_in_place(&mut buf, 2);
        assert_eq!(buf, original);

        let mut on_cf = Bs2bCrossfeed::new(
            48_000,
            CrossfeedConfig {
                preset: CrossfeedPreset::Default,
                ..Default::default()
            },
        );
        assert!(on_cf.is_enabled());
        let mut mono = original.clone();
        on_cf.process_in_place(&mut mono, 1);
        assert_eq!(mono, original);
        let mut quad = vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
        let quad_orig = quad.clone();
        on_cf.process_in_place(&mut quad, 4);
        assert_eq!(quad, quad_orig);
    }

    #[test]
    fn presets_bleed_low_freq_and_attenuate_high_freq() {
        for preset in [
            CrossfeedPreset::Default,
            CrossfeedPreset::ChuMoy,
            CrossfeedPreset::JanMeier,
        ] {
            let cfg = CrossfeedConfig {
                preset,
                ..Default::default()
            };
            let mut cf_lo = Bs2bCrossfeed::new(48_000, cfg);
            let mut lo = left_only_sine(48_000, 4096, 100.0);
            cf_lo.process_in_place(&mut lo, 2);
            let r_lo = right_rms_after(&lo, 1024);

            let mut cf_hi = Bs2bCrossfeed::new(48_000, cfg);
            let mut hi = left_only_sine(48_000, 4096, 8000.0);
            cf_hi.process_in_place(&mut hi, 2);
            let r_hi = right_rms_after(&hi, 1024);

            assert!(r_lo > 0.05, "{preset:?}: expected LF crossfeed bleed, got {r_lo}");
            assert!(
                r_lo > r_hi * 4.0,
                "{preset:?}: LF bleed ({r_lo}) must greatly exceed HF bleed ({r_hi})"
            );
        }
    }

    #[test]
    fn reset_clears_filter_state() {
        let cfg = CrossfeedConfig {
            preset: CrossfeedPreset::Default,
            ..Default::default()
        };
        let mut cf = Bs2bCrossfeed::new(48_000, cfg);
        let mut warm = left_only_sine(48_000, 512, 200.0);
        cf.process_in_place(&mut warm, 2);
        cf.reset();

        let mut fresh = Bs2bCrossfeed::new(48_000, cfg);
        let mut a = left_only_sine(48_000, 256, 350.0);
        let mut b = a.clone();
        cf.process_in_place(&mut a, 2);
        fresh.process_in_place(&mut b, 2);
        assert_eq!(a, b);
    }

    fn left_rms_after(buf: &[f64], skip_frames: usize) -> f64 {
        let mut sum = 0.0_f64;
        let mut count = 0usize;
        for frame in buf.as_chunks::<2>().0.iter().skip(skip_frames) {
            sum += frame[0] * frame[0];
            count += 1;
        }
        (sum / count.max(1) as f64).sqrt()
    }

    #[test]
    fn complementary_frequency_response_and_mono_unity() {
        let sr = 48_000;
        for preset in [
            CrossfeedPreset::Default,
            CrossfeedPreset::ChuMoy,
            CrossfeedPreset::JanMeier,
        ] {
            let cfg = CrossfeedConfig {
                preset,
                ..Default::default()
            };
            let (_, target_feed_db) = cfg.effective_params().unwrap();

            // 1. Mono (L == R) must have exact flat unity gain from DC to HF.
            for freq in [40.0, 500.0, 8_000.0, 18_000.0] {
                let mut cf = Bs2bCrossfeed::new(sr, cfg);
                let mut mono = Vec::with_capacity(8192 * 2);
                for i in 0..8192 {
                    let s = 0.5 * (2.0 * PI * freq * i as f64 / sr as f64).sin();
                    mono.push(s);
                    mono.push(s);
                }
                let ref_mono = mono.clone();
                cf.process_in_place(&mut mono, 2);
                let max_err = mono
                    .iter()
                    .zip(ref_mono.iter())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0_f64, f64::max);
                assert!(
                    max_err < 1e-12,
                    "{preset:?} @ {freq}Hz mono unity max err = {max_err}"
                );
            }

            // 2. Direct HF path gain at 8 kHz must stay within ±0.3 dB of 0 dB.
            let mut cf_hi = Bs2bCrossfeed::new(sr, cfg);
            let mut hi = left_only_sine(sr, 8192, 8_000.0);
            let in_rms = left_rms_after(&hi, 2048);
            cf_hi.process_in_place(&mut hi, 2);
            let out_l_rms = left_rms_after(&hi, 2048);
            let hi_gain_db = 20.0 * (out_l_rms / in_rms).log10();
            assert!(
                hi_gain_db.abs() < 0.3,
                "{preset:?} HF direct gain @ 8kHz = {hi_gain_db:.3} dB"
            );

            // 3. LF direct-to-crossfeed ratio at 40 Hz must match feed_db within ±0.5 dB.
            let mut cf_lo = Bs2bCrossfeed::new(sr, cfg);
            let mut lo = left_only_sine(sr, 16_384, 40.0);
            cf_lo.process_in_place(&mut lo, 2);
            let l_rms = left_rms_after(&lo, 4096);
            let r_rms = right_rms_after(&lo, 4096);
            let measured_feed_db = 20.0 * (l_rms / r_rms).log10();
            assert!(
                (measured_feed_db - target_feed_db).abs() < 0.5,
                "{preset:?} LF ratio = {measured_feed_db:.3} dB, expected {target_feed_db:.3} dB"
            );

            // 4. Full-scale sweep must never produce NaN/Inf or exceed full scale wildly.
            let mut cf_sw = Bs2bCrossfeed::new(sr, cfg);
            let mut sweep = Vec::with_capacity(8192 * 2);
            for i in 0..8192 {
                let t = i as f64 / 8192.0;
                let phase = 2.0 * PI * (20.0 * t + 10_000.0 * t * t) * 0.2;
                sweep.push(phase.sin());
                sweep.push(0.0);
            }
            cf_sw.process_in_place(&mut sweep, 2);
            assert!(sweep.iter().all(|s| s.is_finite() && s.abs() <= 1.05));
        }
    }
}
