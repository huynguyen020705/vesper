//! Symphonia 0.6 + pure-Rust Opus (`symphonia-opus`) decoder implementation.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use symphonia::core::audio::GenericAudioBufferRef;
use symphonia::core::codecs::audio::well_known::{
    CODEC_ID_AAC, CODEC_ID_ADPCM_G722, CODEC_ID_ADPCM_G726, CODEC_ID_ADPCM_G726LE,
    CODEC_ID_ADPCM_IMA_QT, CODEC_ID_ADPCM_IMA_WAV, CODEC_ID_ADPCM_MS, CODEC_ID_ALAC, CODEC_ID_FLAC,
    CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3, CODEC_ID_OPUS, CODEC_ID_PCM_ALAW, CODEC_ID_PCM_F32BE,
    CODEC_ID_PCM_F32LE, CODEC_ID_PCM_F32LE_PLANAR, CODEC_ID_PCM_F64BE, CODEC_ID_PCM_F64LE,
    CODEC_ID_PCM_F64LE_PLANAR, CODEC_ID_PCM_MULAW, CODEC_ID_PCM_S16BE, CODEC_ID_PCM_S16BE_PLANAR,
    CODEC_ID_PCM_S16LE, CODEC_ID_PCM_S16LE_PLANAR, CODEC_ID_PCM_S24BE, CODEC_ID_PCM_S24BE_PLANAR,
    CODEC_ID_PCM_S24LE, CODEC_ID_PCM_S24LE_PLANAR, CODEC_ID_PCM_S32BE, CODEC_ID_PCM_S32BE_PLANAR,
    CODEC_ID_PCM_S32LE, CODEC_ID_PCM_S32LE_PLANAR, CODEC_ID_PCM_S8, CODEC_ID_PCM_S8_PLANAR,
    CODEC_ID_PCM_U16BE, CODEC_ID_PCM_U16BE_PLANAR, CODEC_ID_PCM_U16LE, CODEC_ID_PCM_U16LE_PLANAR,
    CODEC_ID_PCM_U24BE, CODEC_ID_PCM_U24BE_PLANAR, CODEC_ID_PCM_U24LE, CODEC_ID_PCM_U24LE_PLANAR,
    CODEC_ID_PCM_U32BE, CODEC_ID_PCM_U32BE_PLANAR, CODEC_ID_PCM_U32LE, CODEC_ID_PCM_U32LE_PLANAR,
    CODEC_ID_PCM_U8, CODEC_ID_PCM_U8_PLANAR, CODEC_ID_VORBIS,
};
use symphonia::core::codecs::audio::{
    AudioCodecId, AudioCodecParameters, AudioDecoder, AudioDecoderOptions,
};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::{Hint, Probe, ProbeOptions};
use symphonia::core::formats::well_known::{FORMAT_ID_AIFF, FORMAT_ID_WAVE};
use symphonia::core::formats::{FormatId, FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTag, StandardVisualKey};
use symphonia::core::units::{Time, TimeBase, Timestamp};

use crate::audio::decoder::AudioSourceDecoder;
use crate::audio::types::{AudioError, AudioFormat, CodecKind, TrackRequest};

/// Maximum probe depth (8 MiB) so streams with large leading cover art/ID3v2 tags still sync.
const MAX_PROBE_DEPTH_BYTES: u32 = 8 * 1024 * 1024;
/// Maximum consecutive undecodable packets before surfacing an error instead of silently skipping.
const MAX_CONSECUTIVE_DECODE_ERRORS: u32 = 32;

static SYMPHONIA_PROBE: OnceLock<Probe> = OnceLock::new();
static CODEC_REGISTRY: OnceLock<CodecRegistry> = OnceLock::new();

/// Basic metadata extracted from Symphonia's container metadata log when `lofty` fails.
#[derive(Debug, Default)]
pub struct SymphoniaFallbackMeta {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub year: Option<u32>,
    pub genre: Option<String>,
    pub cover_bytes: Option<Vec<u8>>,
}

/// Wraps a Symphonia `FormatReader` and `AudioDecoder` with CUE boundary enforcement,
/// container-safe seeking, chained-stream resets, and MP4 Opus `dOps` normalization.
pub struct SymphoniaDecoder {
    path: PathBuf,
    format_reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    audio_format: AudioFormat,
    time_base: Option<TimeBase>,
    start_ts: Timestamp,
    start_frame: u64,
    end_frame: Option<u64>,
    current_frame: u64,
    decoded_any_frames: bool,
    reached_eof: bool,
    consecutive_decode_errors: u32,
    raw_i32_scratch: Vec<i32>,
    raw_f64_scratch: Vec<f64>,
}

impl SymphoniaDecoder {
    /// Opens a file and prepares decoding for FLAC, WAV, ALAC, AIFF, MP3, OGG, AAC, Opus,
    /// WebM/MKV, MP4/M4A, or CAF containers.
    pub fn open(req: &TrackRequest) -> Result<Self, AudioError> {
        let file = File::open(&req.path)?;
        let file_len = file.metadata().ok().map(|m| m.len());
        let format_reader = probe_file(&req.path, file)?;
        let format_id = format_reader.format_info().format;

        let extracted = extract_audio_track(format_reader.as_ref(), &req.path)?;
        let track_id = extracted.track_id;
        let mut audio_params = extracted.audio_params;
        let time_base = extracted.time_base;
        let start_ts = extracted.start_ts;
        let total_frames_file = extracted.total_frames;

        if audio_params.codec == CODEC_ID_OPUS
            && let Some(extra) = audio_params.extra_data.as_mut()
        {
            normalize_opus_extra_data(extra);
        }

        let decoder = codec_registry()
            .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
            .map_err(|e| AudioError::Decode(format!("failed to create decoder: {e}")))?;

        let resolved_params = decoder.codec_params();
        let sample_rate = resolved_params
            .sample_rate
            .or(audio_params.sample_rate)
            .ok_or_else(|| AudioError::Decode("missing sample rate in stream".to_owned()))?;
        let channels = resolved_params
            .channels
            .as_ref()
            .or(audio_params.channels.as_ref())
            .map(|c| c.count() as u16)
            .unwrap_or(2);
        let bit_depth = resolved_params
            .bits_per_sample
            .or(audio_params.bits_per_sample)
            .or(audio_params.bits_per_coded_sample)
            .map(|b| b.clamp(8, 32) as u16)
            .unwrap_or(16);

        let codec = detect_codec(audio_params.codec, format_id, &req.path);
        let total_frames_resolved = total_frames_file.or_else(|| {
            let track = format_reader.tracks().iter().find(|t| t.id == track_id)?;
            estimate_total_frames(track.num_frames, track.duration, time_base, sample_rate).or_else(
                || {
                    // Matroska / WebM (`MkvReader`) stores duration on `media_info()` rather than
                    // on individual `Track` structs.
                    let mi = format_reader.media_info();
                    estimate_total_frames(None, mi.duration, mi.time_base, sample_rate)
                },
            )
        });

        let start_frame = req.start_frame.unwrap_or(0);
        let end_frame = req.end_frame;

        let effective_frames = match (end_frame, total_frames_resolved) {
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
            path: req.path.clone(),
            format_reader,
            decoder,
            track_id,
            audio_format,
            time_base,
            start_ts,
            start_frame,
            end_frame,
            current_frame: 0,
            decoded_any_frames: false,
            reached_eof: false,
            consecutive_decode_errors: 0,
            raw_i32_scratch: Vec::new(),
            raw_f64_scratch: Vec::new(),
        };

        if start_frame > 0 {
            this.seek_absolute(start_frame)?;
        }

        Ok(this)
    }

    fn rebuild_decoder_after_reset(&mut self) -> Result<(), AudioError> {
        let track = self
            .format_reader
            .tracks()
            .iter()
            .find(|t| t.id == self.track_id)
            .or_else(|| self.format_reader.default_track(TrackType::Audio))
            .or_else(|| self.format_reader.first_track_known_codec(TrackType::Audio))
            .ok_or_else(|| AudioError::Decode("no audio track after stream reset".to_owned()))?;

        let new_track_id = track.id;
        let new_tb = track.time_base;
        let new_start_ts = track.start_ts;
        let mut params = match &track.codec_params {
            Some(CodecParameters::Audio(p)) => p.clone(),
            _ => {
                return Err(AudioError::Decode(
                    "missing audio codec parameters after stream reset".to_owned(),
                ));
            }
        };

        if params.codec == CODEC_ID_OPUS
            && let Some(extra) = params.extra_data.as_mut()
        {
            normalize_opus_extra_data(extra);
        }

        let new_decoder = codec_registry()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())
            .map_err(|e| AudioError::Decode(format!("failed to rebuild decoder on reset: {e}")))?;

        let resolved = new_decoder.codec_params();
        if let Some(sr) = resolved.sample_rate.or(params.sample_rate) {
            self.audio_format.sample_rate = sr;
        }
        if let Some(ch) = resolved.channels.as_ref().or(params.channels.as_ref()) {
            self.audio_format.channels = ch.count() as u16;
        }
        self.track_id = new_track_id;
        self.time_base = new_tb;
        self.start_ts = new_start_ts;
        self.decoder = new_decoder;
        self.reached_eof = false;
        Ok(())
    }

    fn reopen_fresh(&mut self) -> Result<(), AudioError> {
        let fresh = Self::open(&TrackRequest {
            path: self.path.clone(),
            start_frame: None,
            end_frame: None,
            replay_gain_track_db: None,
            replay_gain_album_db: None,
            replay_gain_peak: None,
            iso_area: None,
            iso_track_index: None,
            iso_start_lsn: None,
            iso_end_lsn: None,
        })?;
        self.format_reader = fresh.format_reader;
        self.decoder = fresh.decoder;
        self.track_id = fresh.track_id;
        self.time_base = fresh.time_base;
        self.start_ts = fresh.start_ts;
        self.decoded_any_frames = false;
        self.reached_eof = false;
        self.consecutive_decode_errors = 0;
        self.current_frame = 0;
        Ok(())
    }

    fn seek_absolute(&mut self, abs_frame: u64) -> Result<u64, AudioError> {
        // `IsoMp4Reader` clears `cur_atom` at EOF and `MkvReader` pops `Segment` from its EBML
        // stack; reopening before seeking after EOF restores clean demuxer state for all formats.
        if self.reached_eof {
            self.reopen_fresh()?;
            if abs_frame == 0 {
                return Ok(0);
            }
        }

        let sr = self.audio_format.sample_rate.max(1);
        let secs = abs_frame as f64 / sr as f64;
        let tb_matches_rate = self
            .time_base
            .is_some_and(|tb| tb.numer.get() == 1 && tb.denom.get() == sr);

        let seek_res = if tb_matches_rate {
            let mut ts = Timestamp::new(abs_frame as i64);
            if abs_frame == 0 && self.start_ts.is_positive() {
                ts = self.start_ts;
            }
            self.format_reader
                .seek(
                    SeekMode::Accurate,
                    SeekTo::Timestamp {
                        ts,
                        track_id: self.track_id,
                    },
                )
                .or_else(|_| {
                    let time = Time::try_from_secs_f64(secs).unwrap_or(Time::ZERO);
                    self.format_reader.seek(
                        SeekMode::Accurate,
                        SeekTo::Time {
                            time,
                            track_id: Some(self.track_id),
                        },
                    )
                })
        } else {
            let time = Time::try_from_secs_f64(secs).unwrap_or(Time::ZERO);
            self.format_reader.seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(self.track_id),
                },
            )
        };

        let seeked = match seek_res {
            Ok(s) => s,
            Err(first_err) => {
                // Retry once on a freshly opened demuxer if the active reader cannot seek from its
                // current state.
                self.reopen_fresh()?;

                if abs_frame == 0 {
                    return Ok(0);
                }

                let time = Time::try_from_secs_f64(secs).unwrap_or(Time::ZERO);
                match self.format_reader.seek(
                    SeekMode::Accurate,
                    SeekTo::Time {
                        time,
                        track_id: Some(self.track_id),
                    },
                ) {
                    Ok(s) => s,
                    Err(_) => {
                        // Last resort for unseekable/no-cue containers: decode and discard until
                        // we reach `abs_frame`.
                        self.current_frame = 0;
                        let mut skip_f64 = Vec::new();
                        let mut skip_i32 = Vec::new();
                        while self.current_frame < abs_frame {
                            let n = self.decode_next(&mut skip_f64, &mut skip_i32)?;
                            if n == 0 {
                                break;
                            }
                        }
                        if self.current_frame == 0 {
                            return Err(AudioError::Decode(format!("seek failed: {first_err}")));
                        }
                        self.current_frame = self.current_frame.saturating_sub(self.start_frame);
                        return Ok(self.current_frame);
                    }
                }
            }
        };

        self.decoder.reset();
        self.consecutive_decode_errors = 0;

        let landed_abs_frame = if let Some(tb) = self.time_base
            && !tb_matches_rate
        {
            tb.calc_time(seeked.actual_ts)
                .map(|t| ((t.as_nanos().max(0) as f64 * 1e-9) * sr as f64).round() as u64)
                .unwrap_or(abs_frame)
        } else {
            seeked.actual_ts.get().max(0) as u64
        };

        self.current_frame = landed_abs_frame.saturating_sub(self.start_frame);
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
                Ok(None) => {
                    self.reached_eof = true;
                    if !self.decoded_any_frames && self.consecutive_decode_errors > 0 {
                        return Err(AudioError::Decode(format!(
                            "stream contained no decodable audio frames ({} packet errors)",
                            self.consecutive_decode_errors
                        )));
                    }
                    return Ok(0);
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.rebuild_decoder_after_reset()?;
                    continue;
                }
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    self.reached_eof = true;
                    if !self.decoded_any_frames && self.consecutive_decode_errors > 0 {
                        return Err(AudioError::Decode(format!(
                            "stream ended without decodable audio frames ({} packet errors)",
                            self.consecutive_decode_errors
                        )));
                    }
                    return Ok(0);
                }
                Err(e) => return Err(AudioError::Decode(format!("demux error: {e}"))),
            };

            if packet.track_id != self.track_id {
                continue;
            }

            let decoded = match self.decoder.decode(&packet) {
                Ok(buf) => {
                    self.consecutive_decode_errors = 0;
                    buf
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.rebuild_decoder_after_reset()?;
                    continue;
                }
                Err(SymphoniaError::DecodeError(msg)) => {
                    self.consecutive_decode_errors =
                        self.consecutive_decode_errors.saturating_add(1);
                    if self.consecutive_decode_errors >= MAX_CONSECUTIVE_DECODE_ERRORS {
                        return Err(AudioError::Decode(format!(
                            "too many consecutive decode errors ({}): {msg}",
                            self.consecutive_decode_errors
                        )));
                    }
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

            self.decoded_any_frames = true;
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

/// Probes container metadata & embedded front cover via Symphonia when `lofty` fails.
pub fn probe_symphonia_metadata(path: &Path) -> Option<SymphoniaFallbackMeta> {
    let file = File::open(path).ok()?;
    let mut format_reader = probe_file(path, file).ok()?;
    let mut meta = SymphoniaFallbackMeta::default();

    let mut metadata_log = format_reader.metadata();
    let rev = metadata_log.skip_to_latest()?;

    for tag in &rev.media.tags {
        if let Some(std_tag) = &tag.std {
            match std_tag {
                StandardTag::TrackTitle(v) if meta.title.is_none() => {
                    let s = v.trim();
                    if !s.is_empty() {
                        meta.title = Some(s.to_owned());
                    }
                }
                StandardTag::Artist(v) if meta.artist.is_none() => {
                    let s = v.trim();
                    if !s.is_empty() {
                        meta.artist = Some(s.to_owned());
                    }
                }
                StandardTag::AlbumArtist(v) if meta.album_artist.is_none() => {
                    let s = v.trim();
                    if !s.is_empty() {
                        meta.album_artist = Some(s.to_owned());
                    }
                }
                StandardTag::Album(v) if meta.album.is_none() => {
                    let s = v.trim();
                    if !s.is_empty() {
                        meta.album = Some(s.to_owned());
                    }
                }
                StandardTag::TrackNumber(n) if meta.track_number.is_none() => {
                    meta.track_number = Some(*n as u32);
                }
                StandardTag::DiscNumber(n) if meta.disc_number.is_none() => {
                    meta.disc_number = Some(*n as u32);
                }
                StandardTag::RecordingYear(y) | StandardTag::ReleaseYear(y)
                    if meta.year.is_none() =>
                {
                    meta.year = Some(*y as u32);
                }
                StandardTag::RecordingDate(v) | StandardTag::ReleaseDate(v)
                    if meta.year.is_none() =>
                {
                    if v.len() >= 4
                        && let Ok(y) = v[..4].parse::<u32>()
                    {
                        meta.year = Some(y);
                    }
                }
                StandardTag::Genre(v) if meta.genre.is_none() => {
                    let s = v.trim();
                    if !s.is_empty() {
                        meta.genre = Some(s.to_owned());
                    }
                }
                _ => {}
            }
        }
    }

    if let Some(vis) = rev
        .media
        .visuals
        .iter()
        .find(|v| v.usage == Some(StandardVisualKey::FrontCover))
        .or_else(|| rev.media.visuals.first())
        && !vis.data.is_empty()
    {
        meta.cover_bytes = Some(vis.data.to_vec());
    }

    Some(meta)
}

/// Converts ISO/MP4 `dOps` big-endian fields inside an `OpusHead`-prefixed version-0 buffer
/// to RFC 7845 little-endian order (working around `symphonia-format-isomp4 0.6.1`).
///
/// Ogg/Matroska RFC 7845 headers carry version `1` (already little-endian) and are untouched.
pub fn normalize_opus_extra_data(extra: &mut [u8]) {
    if extra.len() < 19 || &extra[..8] != b"OpusHead" || extra[8] != 0 {
        return;
    }
    let pre_skip = u16::from_be_bytes([extra[10], extra[11]]);
    extra[10..12].copy_from_slice(&pre_skip.to_le_bytes());

    let input_rate = u32::from_be_bytes([extra[12], extra[13], extra[14], extra[15]]);
    extra[12..16].copy_from_slice(&input_rate.to_le_bytes());

    let output_gain = i16::from_be_bytes([extra[16], extra[17]]);
    extra[16..18].copy_from_slice(&output_gain.to_le_bytes());
}

fn symphonia_probe() -> &'static Probe {
    SYMPHONIA_PROBE.get_or_init(|| {
        let mut probe = Probe::new_with_options(&ProbeOptions {
            max_probe_depth: MAX_PROBE_DEPTH_BYTES,
            ..Default::default()
        });
        symphonia::default::register_enabled_formats(&mut probe);
        probe
    })
}

fn codec_registry() -> &'static CodecRegistry {
    CODEC_REGISTRY.get_or_init(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        registry.register_audio_decoder::<symphonia_opus::OpusDecoder>();
        registry
    })
}

fn probe_file(path: &Path, first_file: File) -> Result<Box<dyn FormatReader>, AudioError> {
    let probe = symphonia_probe();
    let mut hint = Hint::new();
    let has_ext = if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
        true
    } else {
        false
    };

    let mss = MediaSourceStream::new(Box::new(first_file), Default::default());
    match probe.probe(
        &hint,
        mss,
        FormatOptions::default(),
        MetadataOptions::default(),
    ) {
        Ok(reader) => Ok(reader),
        Err(first_err) if has_ext => {
            // Retry with an empty hint so containers with mismatched extensions
            // (e.g. WebM/MP4 saved as `.opus`, or Opus saved as `.ogg`) still open via magic bytes.
            let retry_file = File::open(path)?;
            let retry_mss = MediaSourceStream::new(Box::new(retry_file), Default::default());
            probe
                .probe(
                    &Hint::new(),
                    retry_mss,
                    FormatOptions::default(),
                    MetadataOptions::default(),
                )
                .map_err(|_| AudioError::UnsupportedFormat(format!("{}: {first_err}", path.display())))
        }
        Err(e) => Err(AudioError::UnsupportedFormat(format!("{}: {e}", path.display()))),
    }
}

struct ExtractedAudioTrack {
    track_id: u32,
    audio_params: AudioCodecParameters,
    time_base: Option<TimeBase>,
    start_ts: Timestamp,
    total_frames: Option<u64>,
}

fn extract_audio_track(
    format_reader: &dyn FormatReader,
    path: &Path,
) -> Result<ExtractedAudioTrack, AudioError> {
    let track = format_reader
        .default_track(TrackType::Audio)
        .or_else(|| format_reader.first_track_known_codec(TrackType::Audio))
        .ok_or_else(|| AudioError::UnsupportedFormat(format!("no audio track in {}", path.display())))?;

    let track_id = track.id;
    let time_base = track.time_base;
    let start_ts = track.start_ts;
    let audio_params = match &track.codec_params {
        Some(CodecParameters::Audio(p)) => p.clone(),
        _ => {
            return Err(AudioError::UnsupportedFormat(format!(
                "missing audio codec parameters in {}",
                path.display()
            )));
        }
    };
    let total_frames = track.num_frames;
    Ok(ExtractedAudioTrack {
        track_id,
        audio_params,
        time_base,
        start_ts,
        total_frames,
    })
}

fn estimate_total_frames(
    num_frames: Option<u64>,
    duration: Option<symphonia::core::units::Duration>,
    time_base: Option<TimeBase>,
    sample_rate: u32,
) -> Option<u64> {
    if let Some(nf) = num_frames {
        return Some(nf);
    }
    let (dur, tb) = (duration?, time_base?);
    let time = tb.calc_duration_saturating(dur);
    let nanos = time.as_nanos();
    if nanos <= 0 || sample_rate == 0 {
        return None;
    }
    Some(((nanos as f64 * 1e-9) * sample_rate as f64).round() as u64)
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

/// Maps Symphonia `AudioCodecId` and container `FormatId` strictly by well-known constants.
pub fn detect_codec(codec_id: AudioCodecId, format_id: FormatId, path: &Path) -> CodecKind {
    match codec_id {
        CODEC_ID_FLAC => CodecKind::Flac,
        CODEC_ID_ALAC => CodecKind::Alac,
        CODEC_ID_MP1 | CODEC_ID_MP2 | CODEC_ID_MP3 => CodecKind::Mp3,
        CODEC_ID_AAC => CodecKind::Aac,
        CODEC_ID_VORBIS => CodecKind::Vorbis,
        CODEC_ID_OPUS => CodecKind::Opus,
        CODEC_ID_PCM_S8
        | CODEC_ID_PCM_S8_PLANAR
        | CODEC_ID_PCM_U8
        | CODEC_ID_PCM_U8_PLANAR
        | CODEC_ID_PCM_S16LE
        | CODEC_ID_PCM_S16LE_PLANAR
        | CODEC_ID_PCM_S16BE
        | CODEC_ID_PCM_S16BE_PLANAR
        | CODEC_ID_PCM_U16LE
        | CODEC_ID_PCM_U16LE_PLANAR
        | CODEC_ID_PCM_U16BE
        | CODEC_ID_PCM_U16BE_PLANAR
        | CODEC_ID_PCM_S24LE
        | CODEC_ID_PCM_S24LE_PLANAR
        | CODEC_ID_PCM_S24BE
        | CODEC_ID_PCM_S24BE_PLANAR
        | CODEC_ID_PCM_U24LE
        | CODEC_ID_PCM_U24LE_PLANAR
        | CODEC_ID_PCM_U24BE
        | CODEC_ID_PCM_U24BE_PLANAR
        | CODEC_ID_PCM_S32LE
        | CODEC_ID_PCM_S32LE_PLANAR
        | CODEC_ID_PCM_S32BE
        | CODEC_ID_PCM_S32BE_PLANAR
        | CODEC_ID_PCM_U32LE
        | CODEC_ID_PCM_U32LE_PLANAR
        | CODEC_ID_PCM_U32BE
        | CODEC_ID_PCM_U32BE_PLANAR
        | CODEC_ID_PCM_F32LE
        | CODEC_ID_PCM_F32LE_PLANAR
        | CODEC_ID_PCM_F32BE
        | CODEC_ID_PCM_F64LE
        | CODEC_ID_PCM_F64LE_PLANAR
        | CODEC_ID_PCM_F64BE
        | CODEC_ID_PCM_ALAW
        | CODEC_ID_PCM_MULAW
        | CODEC_ID_ADPCM_G722
        | CODEC_ID_ADPCM_G726
        | CODEC_ID_ADPCM_G726LE
        | CODEC_ID_ADPCM_MS
        | CODEC_ID_ADPCM_IMA_WAV
        | CODEC_ID_ADPCM_IMA_QT => {
            if format_id == FORMAT_ID_WAVE {
                CodecKind::Wav
            } else if format_id == FORMAT_ID_AIFF {
                CodecKind::Aiff
            } else {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                match ext.as_str() {
                    "wav" | "wave" => CodecKind::Wav,
                    "aif" | "aiff" | "aifc" => CodecKind::Aiff,
                    _ => CodecKind::Pcm,
                }
            }
        }
        _ => CodecKind::Unknown,
    }
}
