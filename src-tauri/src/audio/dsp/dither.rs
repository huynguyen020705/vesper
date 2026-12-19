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
    #[inline]
    pub fn quantize_i16(&mut self, sample: f64) -> i16 {
        let scaled = sample * 32_767.0 + self.next_tpdf_lsb();
        scaled.round().clamp(-32_768.0, 32_767.0) as i16
    }

    /// Quantizes normalized `[-1.0, 1.0]` `f64` to signed 24-bit integer (`[-8388608, 8388607]`).
    #[inline]
    pub fn quantize_i24(&mut self, sample: f64) -> i32 {
        let scaled = sample * 8_388_607.0 + self.next_tpdf_lsb();
        scaled.round().clamp(-8_388_608.0, 8_388_607.0) as i32
    }

    /// Quantizes normalized `[-1.0, 1.0]` `f64` to signed `i32` (no dither needed past 24-bit noise floor).
    #[inline]
    pub fn quantize_i32(&self, sample: f64) -> i32 {
        let scaled = sample * 2_147_483_647.0;
        scaled.round().clamp(-2_147_483_648.0, 2_147_483_647.0) as i32
    }
}
