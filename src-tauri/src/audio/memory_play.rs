//! Memory Play (RAM preloading) decoder eliminating disk I/O jitter during playback.
//!
//! Pre-decodes an entire track into a single compact immutable heap buffer matching the
//! source format:
//! - `1 B/sample` (`Arc<[u8]>`) for Native DSD streams
//! - `2 B/sample` (`Arc<[i16]>`) for ≤16-bit integer lossless PCM
//! - `4 B/sample` (`Arc<[i32]>`) for 24/32-bit integer lossless PCM and DoP v1.1
//! - `4 B/sample` (`Arc<[f32]>`) for lossy codecs (MP3/Opus/AAC/Vorbis) and float PCM with ISP > 0 dBFS
//!
//! Converts samples to normalized `f64` per chunk (`MEMORY_CHUNK_FRAMES`) inside `decode_next`
//! while preserving bit-exact integer/DSD samples for the Bit-Perfect bypass path and full
//! inter-sample peak headroom for lossy/float audio.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::audio::decoder::AudioSourceDecoder;
use crate::audio::types::{AudioError, AudioFormat};

/// Chunk size (in frames) returned by [`MemoryTrackDecoder::decode_next`].
const MEMORY_CHUNK_FRAMES: usize = 1024;

/// Single compact storage representation per preloaded track.
enum CompactSamples {
    /// 16-bit (or ≤16-bit) signed integer PCM (2 bytes/sample).
    PcmI16(Arc<[i16]>),
    /// 24/32-bit signed integer PCM or DoP v1.1 words (4 bytes/sample).
    PcmI32(Arc<[i32]>),
    /// Lossy or float PCM preserving inter-sample peaks above 0 dBFS (4 bytes/sample).
    PcmF32(Arc<[f32]>),
    /// Raw Native DSD byte stream (1 byte/sample).
    DsdU8(Arc<[u8]>),
}

impl CompactSamples {
    fn len(&self) -> usize {
        match self {
            Self::PcmI16(s) => s.len(),
            Self::PcmI32(s) => s.len(),
            Self::PcmF32(s) => s.len(),
            Self::DsdU8(s) => s.len(),
        }
    }

    fn byte_len(&self) -> usize {
        match self {
            Self::PcmI16(s) => s.len().saturating_mul(std::mem::size_of::<i16>()),
            Self::PcmI32(s) => s.len().saturating_mul(std::mem::size_of::<i32>()),
            Self::PcmF32(s) => s.len().saturating_mul(std::mem::size_of::<f32>()),
            Self::DsdU8(s) => s.len().saturating_mul(std::mem::size_of::<u8>()),
        }
    }
}

/// Returns `true` when `format` should default to `f32` RAM storage to preserve float headroom.
pub fn uses_float_storage(format: &AudioFormat) -> bool {
    !format.is_native_dsd && !format.is_dop && !format.codec.is_lossless()
}

/// Result of attempting to pre-load a track into RAM.
pub enum MemoryPreloadResult {
    /// Track fits within the RAM budget and is fully cached in memory.
    Cached {
        decoder: Box<dyn AudioSourceDecoder>,
        bytes_used: usize,
    },
    /// Track exceeds the RAM budget; caller should continue using the streaming decoder.
    SkippedOverBudget { estimated_bytes: usize },
}

/// Immutable RAM-backed audio decoder with zero disk I/O during playback or seeking.
pub struct MemoryTrackDecoder {
    format: AudioFormat,
    samples: CompactSamples,
    inv_scale_i32: f64,
    scale_i32: f64,
    is_dop: bool,
    is_native_dsd: bool,
    cursor_frame: usize,
    total_frames: usize,
}

impl AudioSourceDecoder for MemoryTrackDecoder {
    fn format(&self) -> &AudioFormat {
        &self.format
    }

    fn decode_next(
        &mut self,
        out_f64: &mut Vec<f64>,
        out_i32: &mut Vec<i32>,
    ) -> Result<usize, AudioError> {
        out_f64.clear();
        out_i32.clear();

        if self.cursor_frame >= self.total_frames {
            return Ok(0);
        }

        let ch = self.format.channels.max(1) as usize;
        let remaining = self.total_frames - self.cursor_frame;
        let take = remaining.min(MEMORY_CHUNK_FRAMES);
        let start = self.cursor_frame * ch;
        let end = (self.cursor_frame + take) * ch;
        let count = end - start;

        out_f64.reserve(count);
        out_i32.reserve(count);

        match &self.samples {
            CompactSamples::PcmI16(buf) => {
                // Use `inv_scale_i32` so sub-16-bit PCM (e.g. 8-bit WAV) retains full-scale level.
                let inv = self.inv_scale_i32;
                for &s in &buf[start..end] {
                    out_i32.push(s as i32);
                    out_f64.push(s as f64 * inv);
                }
            }
            CompactSamples::PcmI32(buf) => {
                let slice = &buf[start..end];
                out_i32.extend_from_slice(slice);
                let inv = self.inv_scale_i32;
                for &s in slice {
                    out_f64.push(s as f64 * inv);
                }
            }
            CompactSamples::PcmF32(buf) => {
                let scale = self.scale_i32;
                let max_i = scale - 1.0;
                let min_i = -scale;
                for &s in &buf[start..end] {
                    let v = s as f64;
                    out_f64.push(v);
                    out_i32.push((v * scale).round().clamp(min_i, max_i) as i32);
                }
            }
            CompactSamples::DsdU8(buf) => {
                for &b in &buf[start..end] {
                    out_i32.push(b as i32);
                    out_f64.push((b.count_ones() as f64 - 4.0) * 0.25);
                }
            }
        }

        self.cursor_frame += take;
        Ok(take)
    }

    fn seek(&mut self, frame: u64) -> Result<u64, AudioError> {
        let clamped = (frame as usize).min(self.total_frames);
        self.cursor_frame = clamped;
        Ok(clamped as u64)
    }

    fn is_dop(&self) -> bool {
        self.is_dop
    }

    fn is_native_dsd(&self) -> bool {
        self.is_native_dsd
    }

    fn is_memory_cached(&self) -> bool {
        true
    }
}

/// Returns the compact RAM storage size (in bytes per interleaved sample) for `format`.
pub fn bytes_per_sample(format: &AudioFormat) -> usize {
    if format.is_native_dsd {
        std::mem::size_of::<u8>()
    } else if uses_float_storage(format) {
        std::mem::size_of::<f32>()
    } else if !format.is_dop && format.bit_depth <= 16 {
        std::mem::size_of::<i16>()
    } else {
        std::mem::size_of::<i32>()
    }
}

/// Estimates the compact decoded RAM footprint in bytes for `format`.
pub fn estimate_decoded_bytes(format: &AudioFormat) -> Option<usize> {
    let frames = format.total_frames? as usize;
    let ch = format.channels.max(1) as usize;
    let per_frame_bytes = ch.checked_mul(bytes_per_sample(format))?;
    frames.checked_mul(per_frame_bytes)
}

/// Attempts to decode an entire track into RAM within `max_budget_bytes`.
///
/// If the estimated size (or actual accumulated bytes for unknown-length streams) exceeds
/// `max_budget_bytes`, the streaming `decoder` is rewound to frame 0 and left untouched.
pub fn try_preload_track(
    decoder: &mut dyn AudioSourceDecoder,
    max_budget_bytes: usize,
) -> Result<MemoryPreloadResult, AudioError> {
    match try_preload_track_cancellable(decoder, max_budget_bytes, None)? {
        Some(res) => Ok(res),
        None => Ok(MemoryPreloadResult::SkippedOverBudget { estimated_bytes: 0 }),
    }
}

/// Cancellable variant of [`try_preload_track`] for non-blocking background preload workers.
///
/// Returns `Ok(None)` when aborted early via `cancel`.
pub fn try_preload_track_cancellable(
    decoder: &mut dyn AudioSourceDecoder,
    max_budget_bytes: usize,
    cancel: Option<&AtomicBool>,
) -> Result<Option<MemoryPreloadResult>, AudioError> {
    try_preload_track_abortable(decoder, max_budget_bytes, || {
        cancel.is_some_and(|c| c.load(Ordering::Acquire))
    })
}

/// Predicate-abortable variant of [`try_preload_track`] used by both background preload
/// workers (`AtomicBool`) and foreground `Play` calls (`playback_generation` superseding).
///
/// Returns `Ok(None)` when `should_abort()` returns `true`.
pub fn try_preload_track_abortable<F>(
    decoder: &mut dyn AudioSourceDecoder,
    max_budget_bytes: usize,
    should_abort: F,
) -> Result<Option<MemoryPreloadResult>, AudioError>
where
    F: Fn() -> bool,
{
    if should_abort() {
        return Ok(None);
    }

    let format = decoder.format().clone();
    let is_dop = decoder.is_dop();
    let is_native_dsd = decoder.is_native_dsd();
    let ch = format.channels.max(1) as usize;
    let bps = bytes_per_sample(&format);
    let shift_bits = format.bit_depth.clamp(1, 32) - 1;
    let scale_i32 = (1u64 << shift_bits) as f64;
    let inv_scale_i32 = 1.0 / scale_i32;

    if let Some(est) = estimate_decoded_bytes(&format)
        && est > max_budget_bytes
    {
        return Ok(Some(MemoryPreloadResult::SkippedOverBudget {
            estimated_bytes: est,
        }));
    }

    let initial_cap = format
        .total_frames
        .map(|f| (f as usize).saturating_mul(ch))
        .unwrap_or(0)
        .min(max_budget_bytes / bps.max(1));

    let mut tmp_f64 = Vec::<f64>::with_capacity(4096);
    let mut tmp_i32 = Vec::<i32>::with_capacity(4096);

    let samples = if is_native_dsd {
        let mut buf = Vec::<u8>::with_capacity(initial_cap);
        loop {
            if should_abort() {
                return Ok(None);
            }
            let frames = decoder.decode_next(&mut tmp_f64, &mut tmp_i32)?;
            if frames == 0 {
                break;
            }
            let next_bytes = buf.len().saturating_add(tmp_i32.len()).saturating_mul(bps);
            if next_bytes > max_budget_bytes {
                let _ = decoder.seek(0);
                return Ok(Some(MemoryPreloadResult::SkippedOverBudget {
                    estimated_bytes: next_bytes,
                }));
            }
            buf.reserve(tmp_i32.len());
            for &s in &tmp_i32 {
                buf.push(s as u8);
            }
        }
        CompactSamples::DsdU8(buf.into())
    } else if uses_float_storage(&format) {
        let mut buf = Vec::<f32>::with_capacity(initial_cap);
        loop {
            if should_abort() {
                return Ok(None);
            }
            let frames = decoder.decode_next(&mut tmp_f64, &mut tmp_i32)?;
            if frames == 0 {
                break;
            }
            let next_bytes = buf
                .len()
                .saturating_add(tmp_f64.len())
                .saturating_mul(std::mem::size_of::<f32>());
            if next_bytes > max_budget_bytes {
                let _ = decoder.seek(0);
                return Ok(Some(MemoryPreloadResult::SkippedOverBudget {
                    estimated_bytes: next_bytes,
                }));
            }
            buf.reserve(tmp_f64.len());
            for &s in &tmp_f64 {
                buf.push(s as f32);
            }
        }
        CompactSamples::PcmF32(buf.into())
    } else if !is_dop && format.bit_depth <= 16 {
        let mut buf = Vec::<i16>::with_capacity(initial_cap);
        let mut promoted: Option<Vec<f32>> = None;
        loop {
            if should_abort() {
                return Ok(None);
            }
            let frames = decoder.decode_next(&mut tmp_f64, &mut tmp_i32)?;
            if frames == 0 {
                break;
            }
            if promoted.is_none() && tmp_f64.iter().any(|&v| v.abs() > 1.0) {
                let next_bytes = buf
                    .len()
                    .saturating_add(tmp_f64.len())
                    .saturating_mul(std::mem::size_of::<f32>());
                if next_bytes > max_budget_bytes {
                    let _ = decoder.seek(0);
                    return Ok(Some(MemoryPreloadResult::SkippedOverBudget {
                        estimated_bytes: next_bytes,
                    }));
                }
                let mut fbuf = Vec::<f32>::with_capacity(buf.len() + tmp_f64.len());
                for &s in &buf {
                    fbuf.push((s as f64 * inv_scale_i32) as f32);
                }
                buf = Vec::new();
                promoted = Some(fbuf);
            }
            if let Some(ref mut fbuf) = promoted {
                let next_bytes = fbuf
                    .len()
                    .saturating_add(tmp_f64.len())
                    .saturating_mul(std::mem::size_of::<f32>());
                if next_bytes > max_budget_bytes {
                    let _ = decoder.seek(0);
                    return Ok(Some(MemoryPreloadResult::SkippedOverBudget {
                        estimated_bytes: next_bytes,
                    }));
                }
                fbuf.reserve(tmp_f64.len());
                for &s in &tmp_f64 {
                    fbuf.push(s as f32);
                }
            } else {
                let next_bytes = buf.len().saturating_add(tmp_i32.len()).saturating_mul(bps);
                if next_bytes > max_budget_bytes {
                    let _ = decoder.seek(0);
                    return Ok(Some(MemoryPreloadResult::SkippedOverBudget {
                        estimated_bytes: next_bytes,
                    }));
                }
                buf.reserve(tmp_i32.len());
                for &s in &tmp_i32 {
                    buf.push(s.clamp(i16::MIN as i32, i16::MAX as i32) as i16);
                }
            }
        }
        if let Some(fbuf) = promoted {
            CompactSamples::PcmF32(fbuf.into())
        } else {
            CompactSamples::PcmI16(buf.into())
        }
    } else {
        let mut buf = Vec::<i32>::with_capacity(initial_cap);
        let mut promoted: Option<Vec<f32>> = None;
        loop {
            if should_abort() {
                return Ok(None);
            }
            let frames = decoder.decode_next(&mut tmp_f64, &mut tmp_i32)?;
            if frames == 0 {
                break;
            }
            let needs_float = !is_dop
                && promoted.is_none()
                && (tmp_f64.iter().any(|&v| v.abs() > 1.0)
                    || (format.bit_depth == 32
                        && tmp_f64
                            .iter()
                            .zip(tmp_i32.iter())
                            .any(|(&vf, &vi)| (vf - vi as f64 * inv_scale_i32).abs() > 1e-5)));
            if needs_float {
                let mut fbuf = Vec::<f32>::with_capacity(buf.len() + tmp_f64.len());
                for &s in &buf {
                    fbuf.push((s as f64 * inv_scale_i32) as f32);
                }
                buf = Vec::new();
                promoted = Some(fbuf);
            }
            if let Some(ref mut fbuf) = promoted {
                let next_bytes = fbuf
                    .len()
                    .saturating_add(tmp_f64.len())
                    .saturating_mul(std::mem::size_of::<f32>());
                if next_bytes > max_budget_bytes {
                    let _ = decoder.seek(0);
                    return Ok(Some(MemoryPreloadResult::SkippedOverBudget {
                        estimated_bytes: next_bytes,
                    }));
                }
                fbuf.reserve(tmp_f64.len());
                for &s in &tmp_f64 {
                    fbuf.push(s as f32);
                }
            } else {
                let next_bytes = buf.len().saturating_add(tmp_i32.len()).saturating_mul(bps);
                if next_bytes > max_budget_bytes {
                    let _ = decoder.seek(0);
                    return Ok(Some(MemoryPreloadResult::SkippedOverBudget {
                        estimated_bytes: next_bytes,
                    }));
                }
                buf.extend_from_slice(&tmp_i32);
            }
        }
        if let Some(fbuf) = promoted {
            CompactSamples::PcmF32(fbuf.into())
        } else {
            CompactSamples::PcmI32(buf.into())
        }
    };

    let sample_count = samples.len();
    let total_frames = sample_count / ch;
    let bytes_used = samples.byte_len();

    let cached = MemoryTrackDecoder {
        format,
        samples,
        inv_scale_i32,
        scale_i32,
        is_dop,
        is_native_dsd,
        cursor_frame: 0,
        total_frames,
    };

    Ok(Some(MemoryPreloadResult::Cached {
        decoder: Box::new(cached),
        bytes_used,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::types::CodecKind;

    struct MockDecoder {
        fmt: AudioFormat,
        f64_data: Vec<f64>,
        i32_data: Vec<i32>,
        cursor: usize,
    }

    impl AudioSourceDecoder for MockDecoder {
        fn format(&self) -> &AudioFormat {
            &self.fmt
        }
        fn decode_next(
            &mut self,
            out_f64: &mut Vec<f64>,
            out_i32: &mut Vec<i32>,
        ) -> Result<usize, AudioError> {
            out_f64.clear();
            out_i32.clear();
            let ch = self.fmt.channels as usize;
            let total = self.f64_data.len() / ch;
            if self.cursor >= total {
                return Ok(0);
            }
            let take = (total - self.cursor).min(256);
            let s = self.cursor * ch;
            let e = (self.cursor + take) * ch;
            out_f64.extend_from_slice(&self.f64_data[s..e]);
            out_i32.extend_from_slice(&self.i32_data[s..e]);
            self.cursor += take;
            Ok(take)
        }
        fn seek(&mut self, frame: u64) -> Result<u64, AudioError> {
            self.cursor = frame as usize;
            Ok(frame)
        }
    }

    #[test]
    fn memory_play_preserves_8bit_pcm_amplitude() {
        let fmt = AudioFormat {
            codec: CodecKind::Wav,
            sample_rate: 44_100,
            bit_depth: 8,
            channels: 1,
            total_frames: Some(4),
            bitrate_kbps: None,
            is_dop: false,
            is_native_dsd: false,
            dsd_rate: None,
        };
        assert_eq!(bytes_per_sample(&fmt), 2);
        let i32_data = vec![64, -64, 127, -128];
        let f64_data: Vec<f64> = i32_data.iter().map(|&v| v as f64 / 128.0).collect();
        let mut mock = MockDecoder {
            fmt: fmt.clone(),
            f64_data: f64_data.clone(),
            i32_data: i32_data.clone(),
            cursor: 0,
        };
        let MemoryPreloadResult::Cached { mut decoder, bytes_used } =
            try_preload_track(&mut mock, 1024 * 1024).unwrap()
        else {
            panic!("expected cached");
        };
        assert_eq!(Some(bytes_used), estimate_decoded_bytes(&fmt));
        let (mut out_f64, mut out_i32) = (Vec::new(), Vec::new());
        assert_eq!(decoder.decode_next(&mut out_f64, &mut out_i32).unwrap(), 4);
        assert_eq!(out_i32, i32_data);
        let max_err = out_f64
            .iter()
            .zip(f64_data.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f64, f64::max);
        assert!(max_err < 1e-4, "8-bit PCM amplitude lost: max_err={max_err}");
    }

    #[test]
    fn memory_play_preserves_lossy_and_float_isp_peaks_above_zero_dbfs() {
        for (codec, bit_depth) in [(CodecKind::Mp3, 16), (CodecKind::Opus, 16), (CodecKind::Wav, 32)]
        {
            let fmt = AudioFormat {
                codec,
                sample_rate: 48_000,
                bit_depth,
                channels: 1,
                total_frames: Some(4),
                bitrate_kbps: None,
                is_dop: false,
                is_native_dsd: false,
                dsd_rate: None,
            };
            let f64_data = vec![0.5, 1.18, -1.18, 0.0];
            let i32_data = vec![16384, 32767, -32768, 0];
            let mut mock = MockDecoder {
                fmt: fmt.clone(),
                f64_data: f64_data.clone(),
                i32_data,
                cursor: 0,
            };
            let MemoryPreloadResult::Cached { mut decoder, bytes_used } =
                try_preload_track(&mut mock, 1024 * 1024).unwrap()
            else {
                panic!("expected cached for {codec:?}");
            };
            assert_eq!(bytes_used, 4 * 4);
            if uses_float_storage(&fmt) {
                assert_eq!(Some(bytes_used), estimate_decoded_bytes(&fmt));
            }
            let (mut out_f64, mut out_i32) = (Vec::new(), Vec::new());
            assert_eq!(decoder.decode_next(&mut out_f64, &mut out_i32).unwrap(), 4);
            assert!(
                (out_f64[1] - 1.18).abs() < 1e-5 && (out_f64[2] + 1.18).abs() < 1e-5,
                "{codec:?} ISP clipped: {out_f64:?}"
            );
        }
    }

    #[test]
    fn memory_play_cancellable_aborts_cleanly() {
        let fmt = AudioFormat {
            codec: CodecKind::Flac,
            sample_rate: 48_000,
            bit_depth: 16,
            channels: 1,
            total_frames: Some(4),
            bitrate_kbps: None,
            is_dop: false,
            is_native_dsd: false,
            dsd_rate: None,
        };
        let mut mock = MockDecoder {
            fmt,
            f64_data: vec![0.0; 4],
            i32_data: vec![0; 4],
            cursor: 0,
        };
        let cancel = AtomicBool::new(true);
        let res = try_preload_track_cancellable(&mut mock, 1024, Some(&cancel)).unwrap();
        assert!(res.is_none());
    }
}
