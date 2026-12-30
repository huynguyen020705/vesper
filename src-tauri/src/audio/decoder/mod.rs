//! Audio decoder traits, format routing, and container support.

pub mod cue;
pub mod dsd;
pub mod sacd;
pub mod symphonia_dec;
pub mod wavpack_dec;

use crate::audio::types::{AudioError, AudioFormat, DsdMode, DsdPcmConfig, TrackRequest};

/// Common interface implemented by Symphonia, native DSD, WavPack, and SACD ISO decoders.
pub trait AudioSourceDecoder: Send {
    /// Returns the source format descriptor (for DoP, `sample_rate` is the carrier PCM rate).
    fn format(&self) -> &AudioFormat;

    /// Decodes the next chunk of interleaved frames.
    ///
    /// - `out_f64`: normalized `[-1.0, 1.0]` samples for DSP & FFT tap.
    /// - `out_i32`: bit-exact signed integer samples scaled to `format().bit_depth`
    ///   (or 24-bit DoP / 8-bit Native DSD frames when applicable).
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

    /// True if this decoder emits raw packed 1-bit DSD bytes (8 bits/sample) in `out_i32`.
    fn is_native_dsd(&self) -> bool {
        false
    }

    /// True if this decoder is already backed by an in-memory RAM cache (`MemoryTrackDecoder`).
    fn is_memory_cached(&self) -> bool {
        false
    }
}

/// Opens the appropriate decoder for a [`TrackRequest`] using default [`DsdPcmConfig`].
pub fn open_decoder(
    req: &TrackRequest,
    dsd_mode: DsdMode,
) -> Result<Box<dyn AudioSourceDecoder>, AudioError> {
    open_decoder_with_config(req, dsd_mode, DsdPcmConfig::default())
}

/// Opens the appropriate decoder for a [`TrackRequest`] with explicit multi-stage DSD settings.
pub fn open_decoder_with_config(
    req: &TrackRequest,
    dsd_mode: DsdMode,
    dsd_pcm: DsdPcmConfig,
) -> Result<Box<dyn AudioSourceDecoder>, AudioError> {
    let ext = req
        .path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "dsf" | "dff" => {
            let dec = dsd::DsdDecoder::open_with_config(req, dsd_mode, dsd_pcm)?;
            Ok(Box::new(dec))
        }
        "wv" => {
            let dec = wavpack_dec::WavPackDecoder::open_with_config(req, dsd_mode, dsd_pcm)?;
            Ok(Box::new(dec))
        }
        "iso" => {
            let dec = sacd::SacdIsoDecoder::open_with_config(req, dsd_mode, dsd_pcm)?;
            Ok(Box::new(dec))
        }
        _ => {
            let dec = symphonia_dec::SymphoniaDecoder::open(req)?;
            Ok(Box::new(dec))
        }
    }
}
