//! Symphonia 0.6 + pure-Rust Opus (`symphonia-opus`) decoder implementation.

use std::fs::File;

use symphonia::core::audio::GenericAudioBufferRef;
use symphonia::core::codecs::audio::{AudioCodecId, AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::units::Timestamp;

use crate::audio::decoder::AudioSourceDecoder;
use crate::audio::types::{AudioError, AudioFormat, CodecKind, TrackRequest};

/// Wraps a Symphonia `FormatReader` and `AudioDecoder` with CUE boundary enforcement.
pub struct SymphoniaDecoder {
    format_reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    audio_format: AudioFormat,
    start_frame: u64,
    end_frame: Option<u64>,
    current_frame: u64,
    raw_i32_scratch: Vec<i32>,
    raw_f64_scratch: Vec<f64>,
}

impl SymphoniaDecoder {
    /// Opens a file and prepares decoding for FLAC, WAV, ALAC, AIFF, MP3, OGG, AAC, or Opus.
    pub fn open(req: &TrackRequest) -> Result<Self, AudioError> {
        let file = File::open(&req.path)?;
        let file_len = file.metadata().ok().map(|m| m.len());
        let mss = MediaSourceStream::new(Box::new(file), Default::default());

        let mut hint = Hint::new();
        if let Some(ext) = req.path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }

        let probe = symphonia::default::get_probe();
        let format_reader = probe
            .probe(
                &hint,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| AudioError::UnsupportedFormat(format!("{}: {e}", req.path.display())))?;

        let track = format_reader
            .default_track(TrackType::Audio)
            .or_else(|| format_reader.first_track_known_codec(TrackType::Audio))
            .ok_or_else(|| {
                AudioError::UnsupportedFormat(format!("no audio track in {}", req.path.display()))
            })?;

        let track_id = track.id;
        let audio_params = match &track.codec_params {
            Some(CodecParameters::Audio(p)) => p.clone(),
            _ => {
                return Err(AudioError::UnsupportedFormat(format!(
                    "missing audio codec parameters in {}",
                    req.path.display()
                )));
            }
        };

        let registry = build_codec_registry();
        let decoder = registry
            .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
            .map_err(|e| AudioError::Decode(format!("failed to create decoder: {e}")))?;

        let sample_rate = audio_params
            .sample_rate
            .ok_or_else(|| AudioError::Decode("missing sample rate in stream".to_owned()))?;
        let channels = audio_params
            .channels
            .as_ref()
            .map(|c| c.count() as u16)
            .unwrap_or(2);
        let bit_depth = audio_params
            .bits_per_sample
            .or(audio_params.bits_per_coded_sample)
            .map(|b| b.clamp(8, 32) as u16)
            .unwrap_or(16);

        let codec = detect_codec(audio_params.codec, &req.path);
        let total_frames_file = track.num_frames;
        let start_frame = req.start_frame.unwrap_or(0);
        let end_frame = req.end_frame;

        let effective_frames = match (end_frame, total_frames_file) {
            (Some(end), _) => Some(end.saturating_sub(start_frame)),
            (None, Some(total)) => Some(total.saturating_sub(start_frame)),
            (None, None) => None,
        };

        let bitrate_kbps = match (file_len, effective_frames) {
            (Some(bytes), Some(frames)) if frames > 0 && sample_rate > 0 => {
                let secs = frames as f64 / sample_rate as f64;
                if secs > 0.05 {
                    Some(((bytes as f64 * 8.0) / secs / 1000.0).round() as u32)
                } else {
                    None
                }
            }
            _ => None,
        };

        let audio_format = AudioFormat {
            codec,
            sample_rate,
            channels,
            bit_depth,
            total_frames: effective_frames,
            bitrate_kbps,
            is_dop: false,
            is_native_dsd: false,
            dsd_rate: None,
        };

        let mut this = Self {
            format_reader,
            decoder,
            track_id,
            audio_format,
            start_frame,
            end_frame,
            current_frame: 0,
            raw_i32_scratch: Vec::new(),
            raw_f64_scratch: Vec::new(),
        };

        if start_frame > 0 {
            this.seek_absolute(start_frame)?;
        }

        Ok(this)
    }

    fn seek_absolute(&mut self, abs_frame: u64) -> Result<u64, AudioError> {
        let seeked = self
            .format_reader
            .seek(
                SeekMode::Accurate,
                SeekTo::Timestamp {
                    ts: Timestamp::new(abs_frame as i64),
                    track_id: self.track_id,
                },
            )
            .map_err(|e| AudioError::Decode(format!("seek failed: {e}")))?;
        self.decoder.reset();
        self.current_frame = (seeked.actual_ts.get().max(0) as u64).saturating_sub(self.start_frame);
        Ok(self.current_frame)
    }
}

impl AudioSourceDecoder for SymphoniaDecoder {
    fn format(&self) -> &AudioFormat {
        &self.audio_format
    }

    fn decode_next(
        &mut self,
        out_f64: &mut Vec<f64>,
        out_i32: &mut Vec<i32>,
    ) -> Result<usize, AudioError> {
        out_f64.clear();
        out_i32.clear();

        if let Some(end) = self.end_frame
            && self.start_frame + self.current_frame >= end
        {
            return Ok(0);
        }

        loop {
            let packet = match self.format_reader.next_packet() {
                Ok(Some(pkt)) => pkt,
                Ok(None) => return Ok(0),
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(0);
                }
                Err(e) => return Err(AudioError::Decode(format!("demux error: {e}"))),
            };

            if packet.track_id != self.track_id {
                continue;
            }

            let decoded = match self.decoder.decode(&packet) {
                Ok(buf) => buf,
                Err(SymphoniaError::DecodeError(_)) => {
                    // Skip a single corrupt frame cleanly rather than aborting playback.
                    continue;
                }
                Err(e) => return Err(AudioError::Decode(format!("decode error: {e}"))),
            };

            let mut frames = decoded.frames();
            if frames == 0 {
                continue;
            }

            if let Some(end) = self.end_frame {
                let remaining = end.saturating_sub(self.start_frame + self.current_frame) as usize;
                if remaining == 0 {
                    return Ok(0);
                }
                if frames > remaining {
                    frames = remaining;
                }
            }

            let ch = self.audio_format.channels as usize;
            let sample_count = frames * ch;

            // Populate exact integer samples (scaled to source bit depth) for Bit-Perfect bypass,
            // and normalized f64 samples for DSP/FFT.
            extract_samples(
                &decoded,
                self.audio_format.bit_depth,
                sample_count,
                &mut self.raw_i32_scratch,
                &mut self.raw_f64_scratch,
                out_i32,
                out_f64,
            );

            self.current_frame += frames as u64;
            return Ok(frames);
        }
    }

    fn seek(&mut self, frame: u64) -> Result<u64, AudioError> {
        let abs = self.start_frame.saturating_add(frame);
        let clamped = match self.end_frame {
            Some(end) => abs.min(end),
            None => abs,
        };
        self.seek_absolute(clamped)
    }
}

/// Builds a shared Symphonia codec registry including pure-Rust Opus.
fn build_codec_registry() -> CodecRegistry {
    let mut registry = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut registry);
    registry.register_audio_decoder::<symphonia_opus::OpusDecoder>();
    registry
}

/// Converts a Symphonia `GenericAudioBufferRef` into:
/// - `out_i32`: bit-exact signed integers aligned to `bit_depth` (e.g. 16-bit in `[-32768, 32767]`,
///   24-bit in `[-8388608, 8388607]`, 32-bit in `i32::MIN..=i32::MAX`).
/// - `out_f64`: normalized floating-point samples in `[-1.0, 1.0]`.
fn extract_samples(
    buf: &GenericAudioBufferRef<'_>,
    bit_depth: u16,
    sample_count: usize,
    raw_i32: &mut Vec<i32>,
    raw_f64: &mut Vec<f64>,
    out_i32: &mut Vec<i32>,
    out_f64: &mut Vec<f64>,
) {
    raw_i32.clear();
    raw_f64.clear();

    // Symphonia `copy_to_vec_interleaved::<i32>` converts integer buffers cleanly into i32
    // full-scale (MSB-aligned to 32-bit). Shifting right by (32 - bit_depth) recovers the
    // exact original integer sample values for Bit-Perfect integer packing.
    let shift = 32u32.saturating_sub(bit_depth as u32);
    buf.copy_to_vec_interleaved::<i32>(raw_i32);
    buf.copy_to_vec_interleaved::<f64>(raw_f64);

    let take_i32 = raw_i32.len().min(sample_count);
    out_i32.reserve(take_i32);
    for &s in &raw_i32[..take_i32] {
        out_i32.push(s >> shift);
    }

    let take_f64 = raw_f64.len().min(sample_count);
    out_f64.extend_from_slice(&raw_f64[..take_f64]);
}

fn detect_codec(codec_id: AudioCodecId, path: &std::path::Path) -> CodecKind {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    // Prefer exact extension hints for container/lossless disambiguation, falling back to codec ID.
    match ext.as_str() {
        "flac" => CodecKind::Flac,
        "wav" | "wave" => CodecKind::Wav,
        "aif" | "aiff" => CodecKind::Aiff,
        "mp3" => CodecKind::Mp3,
        "opus" => CodecKind::Opus,
        "ogg" | "oga" => {
            if format!("{codec_id:?}").to_ascii_lowercase().contains("opus") {
                CodecKind::Opus
            } else {
                CodecKind::Vorbis
            }
        }
        "m4a" | "alac" | "aac" => {
            let dbg = format!("{codec_id:?}").to_ascii_lowercase();
            if dbg.contains("alac") {
                CodecKind::Alac
            } else if dbg.contains("aac") {
                CodecKind::Aac
            } else {
                CodecKind::Unknown
            }
        }
        _ => {
            let dbg = format!("{codec_id:?}").to_ascii_lowercase();
            if dbg.contains("flac") {
                CodecKind::Flac
            } else if dbg.contains("alac") {
                CodecKind::Alac
            } else if dbg.contains("mp3") {
                CodecKind::Mp3
            } else if dbg.contains("aac") {
                CodecKind::Aac
            } else if dbg.contains("vorbis") {
                CodecKind::Vorbis
            } else if dbg.contains("opus") {
                CodecKind::Opus
            } else if dbg.contains("pcm") {
                CodecKind::Pcm
            } else {
                CodecKind::Unknown
            }
        }
    }
}
