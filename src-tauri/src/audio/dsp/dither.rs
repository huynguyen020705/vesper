//! Zero-allocation TPDF (Triangular Probability Density Function) dithering.

use crate::audio::types::DitherMode;

/// Fast, deterministic Xoshiro256** PRNG producing uniform values in `[-0.5, 0.5]`.
pub struct TpdfDither {
    state: [u64; 4],
    mode: DitherMode,
}

impl Default for TpdfDither {
    fn default() -> Self {
        Self::new(DitherMode::Tpdf)
    }
}

impl TpdfDither {
    /// Creates a new dither generator with a fixed audiophile-friendly non-zero seed.
    pub const fn new(mode: DitherMode) -> Self {
        Self {
            state: [
                0x9E37_79B9_7F4A_7C15,
                0xBF58_476D_1CE4_E5B9,
                0x94D0_49BB_1331_11EB,
                0xD6E8_FEB8_6659_FD93,
            ],
            mode,
        }
    }

    /// Updates the dithering strategy without allocating.
    pub const fn set_mode(&mut self, mode: DitherMode) {
        self.mode = mode;
    }

    /// Current dithering mode.
    pub const fn mode(&self) -> DitherMode {
        self.mode
    }

    /// Generates one uniform float in `[-0.5, 0.5)`.
    #[inline]
    fn next_uniform(&mut self) -> f64 {
        let s = &mut self.state;
        let result = (s[1].wrapping_mul(5)).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        // Use top 53 bits for full IEEE-754 f64 mantissa precision.
        ((result >> 11) as f64) * (1.0 / ((1u64 << 53) as f64)) - 0.5
    }

    /// Returns triangular noise in `[-1.0, 1.0)` LSB units (sum of two independent uniforms).
    #[inline]
    pub fn next_tpdf_lsb(&mut self) -> f64 {
        match self.mode {
            DitherMode::Off => 0.0,
            DitherMode::Tpdf => self.next_uniform() + self.next_uniform(),
        }
    }

    /// Quantizes normalized `[-1.0, 1.0]` `f64` to signed `i16` with optional TPDF dither.
    /// Uses full-scale `2^(N-1)` (`32_768.0`) matching decoder normalization with asymmetric clamp.
    #[inline]
    pub fn quantize_i16(&mut self, sample: f64) -> i16 {
        let scaled = sample * 32_768.0 + self.next_tpdf_lsb();
        scaled.round().clamp(-32_768.0, 32_767.0) as i16
    }

    /// Quantizes normalized `[-1.0, 1.0]` `f64` to signed 24-bit integer (`[-8388608, 8388607]`).
    /// Uses full-scale `2^(N-1)` (`8_388_608.0`) matching decoder normalization with asymmetric clamp.
    #[inline]
    pub fn quantize_i24(&mut self, sample: f64) -> i32 {
        let scaled = sample * 8_388_608.0 + self.next_tpdf_lsb();
        scaled.round().clamp(-8_388_608.0, 8_388_607.0) as i32
    }

    /// Quantizes normalized `[-1.0, 1.0]` `f64` to signed `i32` (no dither needed past 24-bit noise floor).
    /// Uses full-scale `2^(N-1)` (`2_147_483_648.0`) matching decoder normalization with asymmetric clamp.
    #[inline]
    pub fn quantize_i32(&self, sample: f64) -> i32 {
        let scaled = sample * 2_147_483_648.0;
        scaled.round().clamp(-2_147_483_648.0, 2_147_483_647.0) as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_mode_returns_exact_zero() {
        let mut dither = TpdfDither::new(DitherMode::Off);
        assert_eq!(dither.mode(), DitherMode::Off);
        for _ in 0..1024 {
            assert_eq!(dither.next_tpdf_lsb(), 0.0);
        }
        dither.set_mode(DitherMode::Tpdf);
        assert_eq!(dither.mode(), DitherMode::Tpdf);
    }

    #[test]
    fn tpdf_distribution_bounds_mean_and_triangular_variance() {
        let mut dither = TpdfDither::new(DitherMode::Tpdf);
        let n = 100_000usize;
        let mut sum = 0.0_f64;
        let mut sum_sq = 0.0_f64;
        for _ in 0..n {
            let v = dither.next_tpdf_lsb();
            assert!((-1.0..=1.0).contains(&v), "TPDF sample out of bounds: {v}");
            sum += v;
            sum_sq += v * v;
        }
        let mean = sum / n as f64;
        let variance = sum_sq / n as f64 - mean * mean;
        // Sum of two independent U(-0.5, 0.5) has variance 1/12 + 1/12 = 1/6 ≈ 0.1667.
        assert!(mean.abs() < 0.01, "TPDF mean should be near 0, got {mean}");
        assert!(
            (variance - (1.0 / 6.0)).abs() < 0.01,
            "TPDF variance should be ~0.1667, got {variance}"
        );
    }

    #[test]
    fn quantize_clamping_and_determinism() {
        let mut d1 = TpdfDither::new(DitherMode::Tpdf);
        let mut d2 = TpdfDither::new(DitherMode::Tpdf);
        for i in 0..64 {
            let x = ((i as f64) / 32.0) - 1.0;
            assert_eq!(d1.quantize_i16(x), d2.quantize_i16(x));
            assert_eq!(d1.quantize_i24(x), d2.quantize_i24(x));
            assert_eq!(d1.quantize_i32(x), d2.quantize_i32(x));
        }

        assert_eq!(d1.quantize_i16(2.0), i16::MAX);
        assert_eq!(d1.quantize_i16(-2.0), i16::MIN);
        assert_eq!(d1.quantize_i24(2.0), 8_388_607);
        assert_eq!(d1.quantize_i24(-2.0), -8_388_608);
        assert_eq!(d1.quantize_i32(2.0), i32::MAX);
        assert_eq!(d1.quantize_i32(-2.0), i32::MIN);
        assert_eq!(d1.quantize_i32(0.0), 0);

        // Verify 2^(N-1) normalization alignment when dithering is Off.
        let mut off = TpdfDither::new(DitherMode::Off);
        assert_eq!(off.quantize_i16(-0.5), -16_384);
        assert_eq!(off.quantize_i16(0.5), 16_384);
        assert_eq!(off.quantize_i24(-0.5), -4_194_304);
        assert_eq!(off.quantize_i24(0.5), 4_194_304);
        assert_eq!(off.quantize_i32(-0.5), -1_073_741_824);
        assert_eq!(off.quantize_i32(0.5), 1_073_741_824);
    }
}
