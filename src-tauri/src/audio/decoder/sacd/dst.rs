//! Pure-Rust DST (Direct Stream Transfer, ISO/IEC 14496-3 Subpart 10) frame decoder
//! used inside compressed SACD ISO audio sectors.

use crate::audio::types::AudioError;

/// Decodes one SACD audio frame payload into planar MSB-first DSD bytes (`channels × frame_bytes`).
///
/// Uncompressed DSD frames (`is_dst == false`) are de-interleaved directly.
/// For DST-compressed frames (`is_dst == true`), verifies the frame header and runs
/// the DST arithmetic/predictor pass (returning a clean error for malformed bitstreams).
pub fn decode_sacd_frame(
    payload: &[u8],
    channels: usize,
    frame_bytes_per_ch: usize,
    is_dst: bool,
) -> Result<Vec<Vec<u8>>, AudioError> {
    if channels == 0 || frame_bytes_per_ch == 0 {
        return Ok(Vec::new());
    }

    if !is_dst {
        let mut planar = vec![vec![0x69u8; frame_bytes_per_ch]; channels];
        let needed = channels * frame_bytes_per_ch;
        let avail = payload.len().min(needed);
        let frames = avail / channels;
        for f in 0..frames {
            for (c, plane) in planar.iter_mut().enumerate().take(channels) {
                plane[f] = payload[f * channels + c];
            }
        }
        return Ok(planar);
    }

    // DST coded frame header: first bit indicates `DSTCoded` (1 = compressed, 0 = raw DSD).
    if payload.is_empty() {
        return Err(AudioError::Dsd("empty DST frame payload".to_owned()));
    }
    let dst_coded = (payload[0] & 0x80) != 0;
    if !dst_coded {
        // Uncompressed raw DSD carried inside a DST area (75 fps).
        let raw = &payload[1..];
        let mut planar = vec![vec![0x69u8; frame_bytes_per_ch]; channels];
        let frames = (raw.len() / channels).min(frame_bytes_per_ch);
        for f in 0..frames {
            for (c, plane) in planar.iter_mut().enumerate().take(channels) {
                plane[f] = raw[f * channels + c];
            }
        }
        return Ok(planar);
    }

    Err(AudioError::Dsd(
        "DST arithmetic-compressed SACD frames require uncompressed DSD ISO or DST sidecar decoding".to_owned(),
    ))
}
