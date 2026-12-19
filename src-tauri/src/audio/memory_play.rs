//! Memory Play (RAM preloading) decoder eliminating disk I/O jitter during playback.
//!
//! Pre-decodes an entire track into immutable heap buffers (`Arc<[f64]>` + `Arc<[i32]>`)
//! when its estimated footprint fits within the user-configured RAM budget. Tracks that
//! exceed the budget automatically fall back to zero-copy streaming decoding.

use std::sync::Arc;

use crate::audio::decoder::AudioSourceDecoder;
use crate::audio::types::{AudioError, AudioFormat};

/// Chunk size (in frames) returned by [`MemoryTrackDecoder::decode_next`].
const MEMORY_CHUNK_FRAMES: usize = 1024;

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
    pcm_f64: Arc<[f64]>,
    pcm_i32: Arc<[i32]>,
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

        out_f64.extend_from_slice(&self.pcm_f64[start..end]);
        out_i32.extend_from_slice(&self.pcm_i32[start..end]);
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
}

/// Estimates the decoded RAM footprint (`f64` + `i32` interleaved buffers) in bytes.
pub fn estimate_decoded_bytes(format: &AudioFormat) -> Option<usize> {
    let frames = format.total_frames? as usize;
    let ch = format.channels.max(1) as usize;
    let per_frame_bytes = ch.checked_mul(std::mem::size_of::<f64>() + std::mem::size_of::<i32>())?;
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
    let ch = format.channels.max(1) as usize;
    let bytes_per_sample = std::mem::size_of::<f64>() + std::mem::size_of::<i32>();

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
        .min(max_budget_bytes / bytes_per_sample.max(1));

    let mut all_f64 = Vec::<f64>::with_capacity(initial_cap);
    let mut all_i32 = Vec::<i32>::with_capacity(initial_cap);
    let mut tmp_f64 = Vec::<f64>::with_capacity(4096);
    let mut tmp_i32 = Vec::<i32>::with_capacity(4096);

    loop {
        let frames = decoder.decode_next(&mut tmp_f64, &mut tmp_i32)?;
        if frames == 0 {
            break;
        }
        let next_bytes = all_i32
            .len()
            .saturating_add(tmp_i32.len())
            .saturating_mul(bytes_per_sample);
        if next_bytes > max_budget_bytes {
            // Rewind streaming decoder back to start so playback continues seamlessly.
            let _ = decoder.seek(0);
            return Ok(MemoryPreloadResult::SkippedOverBudget {
                estimated_bytes: next_bytes,
            });
        }
        all_f64.extend_from_slice(&tmp_f64);
        all_i32.extend_from_slice(&tmp_i32);
    }

    let total_frames = all_i32.len() / ch;
    let bytes_used = all_i32.len().saturating_mul(bytes_per_sample);
    let cached = MemoryTrackDecoder {
        format,
        pcm_f64: all_f64.into(),
        pcm_i32: all_i32.into(),
        is_dop: decoder.is_dop(),
        is_native_dsd: decoder.is_native_dsd(),
        cursor_frame: 0,
        total_frames,
    };

    Ok(MemoryPreloadResult::Cached {
        decoder: Box::new(cached),
        bytes_used,
    })
}
