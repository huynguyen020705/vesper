//! Memory Play (RAM preloading) decoder eliminating disk I/O jitter during playback.
//!
//! Pre-decodes an entire track into a single compact immutable heap buffer matching the
//! source format:
//! - `1 B/sample` (`Arc<[u8]>`) for Native DSD streams
//! - `2 B/sample` (`Arc<[i16]>`) for ≤16-bit integer PCM (6× less RAM than `f64 + i32`)
//! - `4 B/sample` (`Arc<[i32]>`) for 24/32-bit PCM and DoP v1.1 (3× less RAM than `f64 + i32`)
//!
//! Converts samples to normalized `f64` per chunk (`MEMORY_CHUNK_FRAMES`) inside `decode_next`
//! while preserving bit-exact integer/DSD samples for the Bit-Perfect bypass path.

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
    /// Raw Native DSD byte stream (1 byte/sample).
    DsdU8(Arc<[u8]>),
}

impl CompactSamples {
    fn len(&self) -> usize {
        match self {
            Self::PcmI16(s) => s.len(),
            Self::PcmI32(s) => s.len(),
            Self::DsdU8(s) => s.len(),
        }
    }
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
                const INV_I16: f64 = 1.0 / 32_768.0;
                for &s in &buf[start..end] {
                    out_i32.push(s as i32);
                    out_f64.push(s as f64 * INV_I16);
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
    let format = decoder.format().clone();
    let is_dop = decoder.is_dop();
    let is_native_dsd = decoder.is_native_dsd();
    let ch = format.channels.max(1) as usize;
    let bps = bytes_per_sample(&format);

    if let Some(est) = estimate_decoded_bytes(&format)
        && est > max_budget_bytes
    {
        return Ok(MemoryPreloadResult::SkippedOverBudget {
            estimated_bytes: est,
        });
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
            let frames = decoder.decode_next(&mut tmp_f64, &mut tmp_i32)?;
            if frames == 0 {
                break;
            }
            let next_bytes = buf.len().saturating_add(tmp_i32.len()).saturating_mul(bps);
            if next_bytes > max_budget_bytes {
                let _ = decoder.seek(0);
                return Ok(MemoryPreloadResult::SkippedOverBudget {
                    estimated_bytes: next_bytes,
                });
            }
            buf.reserve(tmp_i32.len());
            for &s in &tmp_i32 {
                buf.push(s as u8);
            }
        }
        CompactSamples::DsdU8(buf.into())
    } else if !is_dop && format.bit_depth <= 16 {
        let mut buf = Vec::<i16>::with_capacity(initial_cap);
        loop {
            let frames = decoder.decode_next(&mut tmp_f64, &mut tmp_i32)?;
            if frames == 0 {
                break;
            }
            let next_bytes = buf.len().saturating_add(tmp_i32.len()).saturating_mul(bps);
            if next_bytes > max_budget_bytes {
                let _ = decoder.seek(0);
                return Ok(MemoryPreloadResult::SkippedOverBudget {
                    estimated_bytes: next_bytes,
                });
            }
            buf.reserve(tmp_i32.len());
            for &s in &tmp_i32 {
                buf.push(s.clamp(i16::MIN as i32, i16::MAX as i32) as i16);
            }
        }
        CompactSamples::PcmI16(buf.into())
    } else {
        let mut buf = Vec::<i32>::with_capacity(initial_cap);
        loop {
            let frames = decoder.decode_next(&mut tmp_f64, &mut tmp_i32)?;
            if frames == 0 {
                break;
            }
            let next_bytes = buf.len().saturating_add(tmp_i32.len()).saturating_mul(bps);
            if next_bytes > max_budget_bytes {
                let _ = decoder.seek(0);
                return Ok(MemoryPreloadResult::SkippedOverBudget {
                    estimated_bytes: next_bytes,
                });
            }
            buf.extend_from_slice(&tmp_i32);
        }
        CompactSamples::PcmI32(buf.into())
    };

    let sample_count = samples.len();
    let total_frames = sample_count / ch;
    let bytes_used = sample_count.saturating_mul(bps);
    let shift_bits = format.bit_depth.clamp(1, 32) - 1;
    let inv_scale_i32 = 1.0 / (1u64 << shift_bits) as f64;

    let cached = MemoryTrackDecoder {
        format,
        samples,
        inv_scale_i32,
        is_dop,
        is_native_dsd,
        cursor_frame: 0,
        total_frames,
    };

    Ok(MemoryPreloadResult::Cached {
        decoder: Box::new(cached),
        bytes_used,
    })
}
