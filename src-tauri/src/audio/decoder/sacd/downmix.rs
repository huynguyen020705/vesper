//! Peak-safe ITU-R BS.775 multichannel (5.0 / 5.1) → Stereo (2.0) downmix matrix.

const CENTER_COEFF: f64 = std::f64::consts::FRAC_1_SQRT_2; // -3 dB (1 / sqrt(2))
const SURROUND_COEFF: f64 = std::f64::consts::FRAC_1_SQRT_2; // -3 dB
const NORM_5_0: f64 = 1.0 / (1.0 + CENTER_COEFF + SURROUND_COEFF);

/// Downmixes a single interleaved multichannel frame (`f64`) into stereo `[L, R]`.
///
/// Channel layouts supported:
/// - 2 ch: `[L, R]`
/// - 3 ch: `[L, R, C]`
/// - 4 ch: `[L, R, Ls, Rs]`
/// - 5 ch: `[L, R, C, Ls, Rs]`
/// - 6 ch: `[L, R, C, LFE, Ls, Rs]` (LFE omitted per ITU-R BS.775 recommendation)
pub fn downmix_frame_to_stereo(frame: &[f64]) -> [f64; 2] {
    match frame.len() {
        0 => [0.0, 0.0],
        1 => [frame[0], frame[0]],
        2 => [frame[0], frame[1]],
        3 => {
            let norm = 1.0 / (1.0 + CENTER_COEFF);
            [
                ((frame[0] + frame[2] * CENTER_COEFF) * norm).clamp(-1.0, 1.0),
                ((frame[1] + frame[2] * CENTER_COEFF) * norm).clamp(-1.0, 1.0),
            ]
        }
        4 => {
            let norm = 1.0 / (1.0 + SURROUND_COEFF);
            [
                ((frame[0] + frame[2] * SURROUND_COEFF) * norm).clamp(-1.0, 1.0),
                ((frame[1] + frame[3] * SURROUND_COEFF) * norm).clamp(-1.0, 1.0),
            ]
        }
        5 => [
            ((frame[0] + frame[2] * CENTER_COEFF + frame[3] * SURROUND_COEFF) * NORM_5_0)
                .clamp(-1.0, 1.0),
            ((frame[1] + frame[2] * CENTER_COEFF + frame[4] * SURROUND_COEFF) * NORM_5_0)
                .clamp(-1.0, 1.0),
        ],
        _ => [
            ((frame[0] + frame[2] * CENTER_COEFF + frame[4] * SURROUND_COEFF) * NORM_5_0)
                .clamp(-1.0, 1.0),
            ((frame[1] + frame[2] * CENTER_COEFF + frame[5] * SURROUND_COEFF) * NORM_5_0)
                .clamp(-1.0, 1.0),
        ],
    }
}
