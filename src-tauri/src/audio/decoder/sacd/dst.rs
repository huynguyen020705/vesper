//! SACD ISO (`.iso`) frame unpacking for **uncompressed** DSD streams.
//!
//! Vesper currently supports **only uncompressed** SACD ISO frames:
//! - Standard uncompressed DSD areas (`is_dst == false`).
//! - Uncompressed frames carried inside a DST-flagged area (`is_dst == true` with `DSTCoded == 0`).
//!
//! **DST-compressed** frames (`DSTCoded == 1`, ISO/IEC 14496-3 Subpart 10 arithmetic/predictor
//! coding) are **not supported yet** and return [`AudioError::UnsupportedDst`].

use crate::audio::types::AudioError;

/// Byte length of the uncompressed frame header inside a DST-flagged SACD area.
///
/// Per ISO/IEC 14496-3 Subpart 10 (see reference `libdstdec` / `libsacd`):
/// - Bit 7 (MSB): `DSTCoded` (`0` = raw uncompressed DSD, `1` = DST-compressed)
/// - Bit 6: unused / `DstXbits.Bit`
/// - Bits 5..0: 6-bit stuffing pattern that **must** be `000000`
///
/// Total overhead is 8 bits (1 byte), immediately followed by raw interleaved DSD bytes.
const UNCOMPRESSED_DST_HEADER_LEN: usize = 1;

/// Unpacks one SACD audio frame payload into planar MSB-first DSD bytes (`channels × frame_bytes`).
///
/// - When `is_dst == false`, de-interleaves raw DSD bytes directly (padding short tails with
///   DSD silence `0x69`).
/// - When `is_dst == true`, validates the 1-byte frame header per ISO/IEC 14496-3 Subpart 10:
///   returns [`AudioError::UnsupportedDst`] if `DSTCoded == 1`, returns [`AudioError::Dsd`] if
///   the payload is shorter than the header or has non-zero stuffing bits, and de-interleaves
///   the raw DSD payload otherwise.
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
        return Ok(deinterleave_dsd_bytes(payload, channels, frame_bytes_per_ch));
    }

    if payload.len() < UNCOMPRESSED_DST_HEADER_LEN {
        return Err(AudioError::Dsd(
            "DST frame payload shorter than 1-byte header".to_owned(),
        ));
    }

    let header = payload[0];
    let dst_coded = (header & 0x80) != 0;
    if dst_coded {
        return Err(AudioError::UnsupportedDst);
    }

    // Per ISO/IEC 14496-3 Subpart 10, the trailing 6 stuffing bits must all be zero.
    let stuffing_bits = header & 0x3F;
    if stuffing_bits != 0 {
        return Err(AudioError::Dsd(format!(
            "invalid uncompressed DST frame header stuffing bits (0x{stuffing_bits:02X})"
        )));
    }

    let raw = &payload[UNCOMPRESSED_DST_HEADER_LEN..];
    Ok(deinterleave_dsd_bytes(raw, channels, frame_bytes_per_ch))
}

fn deinterleave_dsd_bytes(
    raw: &[u8],
    channels: usize,
    frame_bytes_per_ch: usize,
) -> Vec<Vec<u8>> {
    let mut planar = vec![vec![0x69u8; frame_bytes_per_ch]; channels];
    let needed = channels.saturating_mul(frame_bytes_per_ch);
    let avail = raw.len().min(needed);
    let frames = avail / channels;
    for f in 0..frames {
        for (c, plane) in planar.iter_mut().enumerate().take(channels) {
            plane[f] = raw[f * channels + c];
        }
    }
    planar
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncompressed_non_dst_frame_deinterleaves_correctly() {
        let payload = [0x10u8, 0x20, 0x30, 0x40, 0x50, 0x60];
        let planar = decode_sacd_frame(&payload, 2, 3, false)
            .expect("uncompressed non-DST frame should decode");
        assert_eq!(planar.len(), 2);
        assert_eq!(planar[0], vec![0x10, 0x30, 0x50]);
        assert_eq!(planar[1], vec![0x20, 0x40, 0x60]);
    }

    #[test]
    fn uncompressed_dst_flagged_frame_accepts_zero_stuffing_and_ignores_xbit() {
        // Header 0x00: DSTCoded=0, Xbit=0, stuffing=0.
        let payload0 = [0x00u8, 0xAA, 0xBB, 0xCC, 0xDD];
        let p0 = decode_sacd_frame(&payload0, 2, 2, true)
            .expect("uncompressed DST frame with 0x00 header should decode");
        assert_eq!(p0[0], vec![0xAA, 0xCC]);
        assert_eq!(p0[1], vec![0xBB, 0xDD]);

        // Header 0x40: DSTCoded=0, Xbit=1, stuffing=0.
        let payload1 = [0x40u8, 0x11, 0x22, 0x33, 0x44];
        let p1 = decode_sacd_frame(&payload1, 2, 2, true)
            .expect("uncompressed DST frame with 0x40 header should decode");
        assert_eq!(p1[0], vec![0x11, 0x33]);
        assert_eq!(p1[1], vec![0x22, 0x44]);
    }

    #[test]
    fn uncompressed_dst_header_rejects_nonzero_stuffing() {
        let payload = [0x01u8, 0xAA, 0xBB];
        let err = decode_sacd_frame(&payload, 2, 1, true)
            .expect_err("non-zero stuffing bits must be rejected");
        assert!(matches!(err, AudioError::Dsd(_)));
    }

    #[test]
    fn compressed_dst_frame_returns_unsupported_dst() {
        let payload = [0x80u8, 0x12, 0x34, 0x56];
        let err = decode_sacd_frame(&payload, 2, 2, true)
            .expect_err("DST-compressed frame must return Err");
        assert!(matches!(err, AudioError::UnsupportedDst));
        assert_eq!(err.to_string(), "DST-compressed SACD is not supported yet");
    }

    #[test]
    fn empty_and_short_payloads_do_not_panic() {
        // Empty DST payload -> clean error, no panic.
        assert!(matches!(
            decode_sacd_frame(&[], 2, 4, true),
            Err(AudioError::Dsd(_))
        ));

        // Header-only DST payload (0 bytes of DSD data) -> padded with silence 0x69.
        let header_only = decode_sacd_frame(&[0x00], 2, 3, true)
            .expect("header-only uncompressed DST payload should pad with 0x69");
        assert_eq!(header_only[0], vec![0x69, 0x69, 0x69]);
        assert_eq!(header_only[1], vec![0x69, 0x69, 0x69]);

        // Empty and short non-DST payloads -> padded with silence 0x69.
        let empty_raw = decode_sacd_frame(&[], 2, 2, false)
            .expect("empty raw payload should pad with 0x69");
        assert_eq!(empty_raw, vec![vec![0x69, 0x69], vec![0x69, 0x69]]);

        let short_raw = decode_sacd_frame(&[0xAB, 0xCD, 0xEF], 2, 3, false)
            .expect("short raw payload should not panic");
        assert_eq!(short_raw[0], vec![0xAB, 0x69, 0x69]);
        assert_eq!(short_raw[1], vec![0xCD, 0x69, 0x69]);
    }
}
