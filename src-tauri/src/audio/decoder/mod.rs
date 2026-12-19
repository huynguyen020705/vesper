//! Audio decoder traits, format routing, and container support.

pub mod cue;
pub mod dsd;
pub mod symphonia_dec;

use crate::audio::types::{AudioError, AudioFormat, DsdMode, TrackRequest};

/// Common interface implemented by Symphonia and native DSD decoders.
pub trait AudioSourceDecoder: Send {
    /// Returns the source format descriptor (for DoP, `sample_rate` is the carrier PCM rate).
    fn format(&self) -> &AudioFormat;

    /// Decodes the next chunk of interleaved frames.
    ///
    /// - `out_f64`: normalized `[-1.0, 1.0]` samples for DSP & FFT tap.
    /// - `out_i32`: bit-exact signed integer samples scaled to `format().bit_depth`
    ///   (or 24-bit DoP frames when `is_dop() == true`).
    ///
    /// Returns the number of decoded **frames** (`0` indicates EOF).
    fn decode_next(
        &mut self,
        out_f64: &mut Vec<f64>,
        out_i32: &mut Vec<i32>,
    ) -> Result<usize, AudioError>;

    /// Seeks relative to the track start (`0` = `req.start_frame`).
    /// Returns the actual landed frame offset relative to track start.
    fn seek(&mut self, frame: u64) -> Result<u64, AudioError>;

    /// True if this decoder emits 24-bit DoP v1.1 frames in `out_i32`.
    fn is_dop(&self) -> bool {
        false
    }
}

/// Opens the appropriate decoder for a [`TrackRequest`].
pub fn open_decoder(
    req: &TrackRequest,
    dsd_mode: DsdMode,
) -> Result<Box<dyn AudioSourceDecoder>, AudioError> {
    let ext = req
        .path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "dsf" | "dff" => {
            let dec = dsd::DsdDecoder::open(req, dsd_mode)?;
            Ok(Box::new(dec))
        }
        _ => {
            let dec = symphonia_dec::SymphoniaDecoder::open(req)?;
            Ok(Box::new(dec))
        }
    }
}
