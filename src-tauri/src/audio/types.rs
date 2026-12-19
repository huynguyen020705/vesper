//! Shared audio types, configuration models, and error definitions.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Unified error type for the Vesper audio engine.
#[derive(Debug, Error)]
pub enum AudioError {
    /// Underlying filesystem or stream I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Decoder initialization or frame decoding failure.
    #[error("decode error: {0}")]
    Decode(String),

    /// Container or codec is not supported.
    #[error("unsupported format: {0}")]
    UnsupportedFormat(String),

    /// DSD parser or converter failure.
    #[error("DSD error: {0}")]
    Dsd(String),

    /// CUE sheet parsing failure.
    #[error("CUE sheet error: {0}")]
    Cue(String),

    /// DSP configuration, resampler, or AutoEQ parsing failure.
    #[error("DSP error: {0}")]
    Dsp(String),

    /// Audio output device or WASAPI error.
    #[error("output error: {0}")]
    Output(String),

    /// Selected output device was disconnected or invalidated.
    #[error("audio device disconnected: {0}")]
    DeviceLost(String),

    /// Requested operation is invalid for the current engine state.
    #[error("invalid state: {0}")]
    InvalidState(String),
}

/// Source codec classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodecKind {
    Flac,
    Wav,
    Alac,
    Aiff,
    Mp3,
    Aac,
    Vorbis,
    Opus,
    Dsf,
    Dff,
    Pcm,
    Unknown,
}

impl CodecKind {
    /// Short uppercase label suitable for UI format badges.
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Flac => "FLAC",
            Self::Wav => "WAV",
            Self::Alac => "ALAC",
            Self::Aiff => "AIFF",
            Self::Mp3 => "MP3",
            Self::Aac => "AAC",
            Self::Vorbis => "OGG",
            Self::Opus => "OPUS",
            Self::Dsf => "DSF",
            Self::Dff => "DFF",
            Self::Pcm => "PCM",
            Self::Unknown => "AUDIO",
        }
    }

    /// Returns true if the codec is lossless or DSD.
    pub const fn is_lossless(self) -> bool {
        matches!(
            self,
            Self::Flac | Self::Wav | Self::Alac | Self::Aiff | Self::Dsf | Self::Dff | Self::Pcm
        )
    }
}

/// Wire or internal sample representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SampleFormat {
    I16,
    /// Packed 24-bit little-endian (3 bytes/sample).
    I24Packed,
    /// 24-bit valid audio MSB-aligned inside a 32-bit signed integer container.
    I24In32,
    I32,
    F32,
}

impl SampleFormat {
    /// Bytes occupied per single sample on the wire.
    pub const fn bytes_per_sample(self) -> usize {
        match self {
            Self::I16 => 2,
            Self::I24Packed => 3,
            Self::I24In32 | Self::I32 | Self::F32 => 4,
        }
    }

    /// Container bit width.
    pub const fn container_bits(self) -> u16 {
        (self.bytes_per_sample() * 8) as u16
    }

    /// Valid audio bit depth carried by the sample format.
    pub const fn valid_bits(self) -> u16 {
        match self {
            Self::I16 => 16,
            Self::I24Packed | Self::I24In32 => 24,
            Self::I32 | Self::F32 => 32,
        }
    }

    /// Returns true if this format represents IEEE-754 floating point.
    pub const fn is_float(self) -> bool {
        matches!(self, Self::F32)
    }
}

/// Describes the native format of a decoded audio source stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioFormat {
    pub codec: CodecKind,
    pub sample_rate: u32,
    pub channels: u16,
    /// Nominal source bit depth (1 for native DSD before DoP/PCM conversion).
    pub bit_depth: u16,
    pub total_frames: Option<u64>,
    pub bitrate_kbps: Option<u32>,
    /// True when the source stream is native DSD transported as DoP v1.1.
    pub is_dop: bool,
    /// Original DSD rate in Hz (e.g., 2_822_400 for DSD64), if applicable.
    pub dsd_rate: Option<u32>,
}

/// Output stream descriptor for both Bit-Perfect and DSP paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamFormatDescriptor {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub valid_bits_per_sample: u16,
    pub is_float: bool,
    pub is_dop: bool,
}

impl StreamFormatDescriptor {
    /// Bytes per interleaved audio frame.
    pub const fn block_align(self) -> usize {
        (self.channels as usize) * ((self.bits_per_sample as usize) / 8)
    }

    /// Maps this descriptor to Vesper's wire packing format.
    pub const fn to_sample_format(self) -> SampleFormat {
        if self.is_float {
            SampleFormat::F32
        } else {
            match (self.bits_per_sample, self.valid_bits_per_sample) {
                (16, _) => SampleFormat::I16,
                (24, _) => SampleFormat::I24Packed,
                (32, 24) => SampleFormat::I24In32,
                _ => SampleFormat::I32,
            }
        }
    }
}

/// Audio output mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OutputMode {
    #[default]
    WasapiExclusive,
    WasapiShared,
}

/// Upsampling target policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UpsamplingMode {
    /// Keep native source sample rate (bypass resampler).
    #[default]
    Off,
    /// Integer 2x multiple (44.1→88.2 kHz, 48→96 kHz).
    Integer2x,
    /// Integer 4x multiple (44.1→176.4 kHz, 48→192 kHz).
    Integer4x,
    /// Fixed target rate in Hz (e.g. 96_000, 192_000, 384_000).
    FixedRate(u32),
}

/// Resampler filter phase characteristic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FilterPhase {
    #[default]
    LinearPhase,
    MinimumPhase,
}

/// Resampler roll-off steepness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FilterRollOff {
    #[default]
    Steep,
    Gentle,
}

/// Quantization dithering strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DitherMode {
    Off,
    #[default]
    Tpdf,
}

/// ReplayGain application mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ReplayGainMode {
    #[default]
    Off,
    Track,
    Album,
}

/// DSD playback mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DsdMode {
    /// DSD-over-PCM v1.1 (0x05/0xFA alternating markers in 24-bit container).
    #[default]
    DoP,
    /// High-order FIR decimation to multi-bit PCM.
    Pcm,
}

/// Parametric EQ biquad filter type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EqFilterType {
    #[default]
    Peaking,
    LowShelf,
    HighShelf,
}

/// Single parametric EQ band.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EqBand {
    pub enabled: bool,
    pub filter_type: EqFilterType,
    pub freq_hz: f64,
    pub gain_db: f64,
    pub q: f64,
}

/// 10-band parametric EQ configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqConfig {
    pub enabled: bool,
    pub preamp_db: f64,
    pub bands: Vec<EqBand>,
}

impl Default for EqConfig {
    fn default() -> Self {
        const FREQS: [f64; 10] = [
            31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
        ];
        let bands = FREQS
            .iter()
            .map(|&freq_hz| EqBand {
                enabled: true,
                filter_type: EqFilterType::Peaking,
                freq_hz,
                gain_db: 0.0,
                q: 1.41,
            })
            .collect();
        Self {
            enabled: false,
            preamp_db: 0.0,
            bands,
        }
    }
}

/// Optional DSP settings (all skipped when `hard_bypass` is enabled).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DspConfig {
    /// Hard Bit-Perfect bypass switch overriding EQ, ReplayGain, and Upsampling.
    pub hard_bypass: bool,
    pub upsampling: UpsamplingMode,
    pub filter_phase: FilterPhase,
    pub filter_roll_off: FilterRollOff,
    pub dither: DitherMode,
    pub replay_gain: ReplayGainMode,
    pub eq: EqConfig,
}

impl Default for DspConfig {
    fn default() -> Self {
        Self {
            hard_bypass: false,
            upsampling: UpsamplingMode::Off,
            filter_phase: FilterPhase::LinearPhase,
            filter_roll_off: FilterRollOff::Steep,
            dither: DitherMode::Tpdf,
            replay_gain: ReplayGainMode::Off,
            eq: EqConfig::default(),
        }
    }
}

/// Complete engine audio configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioConfig {
    /// Preferred endpoint device ID (`None` = system default render device).
    pub device_id: Option<String>,
    pub output_mode: OutputMode,
    /// Target buffer duration in milliseconds (clamped 10..=200 ms).
    pub buffer_ms: u32,
    pub dsd_mode: DsdMode,
    /// Software volume in linear scale `0.0..=1.0` (only applied in Shared Mode).
    pub shared_volume_linear: f32,
    pub dsp: DspConfig,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            device_id: None,
            output_mode: OutputMode::WasapiExclusive,
            buffer_ms: 25,
            dsd_mode: DsdMode::DoP,
            shared_volume_linear: 1.0,
            dsp: DspConfig::default(),
        }
    }
}

/// Request to open and decode a track or `.cue` virtual segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackRequest {
    pub path: PathBuf,
    /// Optional start frame offset (for CUE sheets).
    pub start_frame: Option<u64>,
    /// Optional exclusive end frame offset (for CUE sheets).
    pub end_frame: Option<u64>,
    pub replay_gain_track_db: Option<f64>,
    pub replay_gain_album_db: Option<f64>,
    pub replay_gain_peak: Option<f64>,
}

impl TrackRequest {
    /// Convenience constructor for a standalone audio file.
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            start_frame: None,
            end_frame: None,
            replay_gain_track_db: None,
            replay_gain_album_db: None,
            replay_gain_peak: None,
        }
    }
}

/// High-level playback state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PlaybackState {
    #[default]
    Stopped,
    Playing,
    Paused,
}

/// Severity for user-facing audio engine notices (mapped to `sonner` toasts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

/// Events emitted asynchronously from the audio engine to upper layers.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AudioEngineEvent {
    StateChanged { state: PlaybackState },
    TrackStarted { path: PathBuf, format: AudioFormat },
    TrackFinished { path: PathBuf },
    SignalPathUpdated { signal_path: crate::audio::signal_path::SignalPath },
    DeviceLost { device_id: String, reason: String },
    DevicesChanged,
    Notice { level: NoticeLevel, message: String },
    Error { message: String },
}
