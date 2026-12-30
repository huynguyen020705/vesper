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

    /// DST-compressed SACD ISO frames are not yet supported.
    #[error("DST-compressed SACD is not supported yet")]
    UnsupportedDst,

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
    WavPack,
    SacdIso,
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
            Self::WavPack => "WV",
            Self::SacdIso => "SACD",
            Self::Pcm => "PCM",
            Self::Unknown => "AUDIO",
        }
    }

    /// Returns true if the codec is lossless or DSD.
    pub const fn is_lossless(self) -> bool {
        matches!(
            self,
            Self::Flac
                | Self::Wav
                | Self::Alac
                | Self::Aiff
                | Self::Dsf
                | Self::Dff
                | Self::WavPack
                | Self::SacdIso
                | Self::Pcm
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
    /// Raw packed 1-bit DSD bytes (8 bits per byte, 1 byte per sample/channel) for ASIO Native DSD.
    DsdRawU8,
}

impl SampleFormat {
    /// Bytes occupied per single sample on the wire.
    pub const fn bytes_per_sample(self) -> usize {
        match self {
            Self::DsdRawU8 => 1,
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
            Self::DsdRawU8 => 8,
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
    /// True when the source stream is raw native DSD bytes for ASIO Native DSD output.
    #[serde(default)]
    pub is_native_dsd: bool,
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
    #[serde(default)]
    pub is_native_dsd: bool,
}

impl StreamFormatDescriptor {
    /// Bytes per interleaved audio frame.
    pub const fn block_align(self) -> usize {
        (self.channels as usize) * ((self.bits_per_sample as usize) / 8)
    }

    /// Maps this descriptor to Vesper's wire packing format.
    pub const fn to_sample_format(self) -> SampleFormat {
        if self.is_native_dsd {
            SampleFormat::DsdRawU8
        } else if self.is_float {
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
    Asio,
    WasapiShared,
}

/// Volume control strategy for Exclusive / ASIO playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VolumeMode {
    /// Fixed 0 dBFS full-scale digital output (preserves Bit-Perfect path).
    #[default]
    FixedFullScale,
    /// Windows Endpoint / DAC UAC2 hardware volume (preserves Bit-Perfect path).
    HardwareEndpoint,
    /// De-zippered 64-bit float software volume + TPDF dither (Enhanced when < 0 dB).
    Software64BitDithered,
}

/// Memory Play (RAM preloading) settings to eliminate disk I/O jitter during playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryPlayConfig {
    pub enabled: bool,
    /// Maximum RAM budget in MiB (`512`, `1024`, or `2048`).
    pub max_budget_mb: u32,
}

impl Default for MemoryPlayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            max_budget_mb: 1024,
        }
    }
}

/// Live clipping and peak level telemetry reported from the DSP / output pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ClipTelemetry {
    pub clip_count: u64,
    pub peak_dbfs: f32,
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
    /// Direct Native DSD stream (requires ASIO Native DSD driver).
    NativeDsd,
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

/// Multi-stage DSD-to-PCM decimation settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DsdPcmConfig {
    /// Target PCM sample rate in Hz (`88_200`, `176_400`, or `352_800`).
    pub target_rate_hz: u32,
    /// Final low-pass cutoff frequency in Hz (`24_000`, `30_000`, or `50_000`).
    pub lowpass_hz: u32,
    /// SACD modulation gain compensation (`0.0` or `6.0` dB).
    pub gain_db: f64,
}

impl Default for DsdPcmConfig {
    fn default() -> Self {
        Self {
            target_rate_hz: 176_400,
            lowpass_hz: 30_000,
            gain_db: 6.0,
        }
    }
}

/// Optional real-time PCM → DSD Sigma-Delta upsampling target rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PcmToDsdRate {
    #[default]
    Off,
    Dsd64,
    Dsd128,
    Dsd256,
}

/// Sigma-Delta modulator loop filter order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PcmToDsdOrder {
    Order5,
    #[default]
    Order7,
}

/// PCM → DSD Sigma-Delta modulator configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PcmToDsdConfig {
    pub rate: PcmToDsdRate,
    pub order: PcmToDsdOrder,
}

/// Partitioned FFT Overlap-Save IR Convolution configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConvolutionConfig {
    pub enabled: bool,
    pub ir_path: Option<String>,
    /// Compensation gain applied to the convolved signal (`-12.0..=+6.0 dB`).
    pub gain_db: f64,
    pub ir_channels: u16,
    pub ir_sample_rate: u32,
    pub ir_frames: usize,
}

impl Default for ConvolutionConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            ir_path: None,
            gain_db: 0.0,
            ir_channels: 0,
            ir_sample_rate: 0,
            ir_frames: 0,
        }
    }
}

/// BS2B (Bauer Stereophonic-to-Binaural) headphone crossfeed presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CrossfeedPreset {
    #[default]
    Off,
    /// Standard BS2B: 700 Hz cutoff, 4.5 dB feed.
    Default,
    /// Chu Moy: 700 Hz cutoff, 6.0 dB feed.
    ChuMoy,
    /// Jan Meier: 650 Hz cutoff, 9.5 dB feed.
    JanMeier,
    Custom,
}

/// BS2B crossfeed configuration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CrossfeedConfig {
    pub preset: CrossfeedPreset,
    /// Cutoff frequency in Hz (`300..=2000`).
    pub fcut_hz: u32,
    /// Crossfeed attenuation level in dB (`1.0..=15.0`).
    pub feed_db: f64,
}

impl Default for CrossfeedConfig {
    fn default() -> Self {
        Self {
            preset: CrossfeedPreset::Off,
            fcut_hz: 700,
            feed_db: 4.5,
        }
    }
}

impl CrossfeedConfig {
    /// Returns the effective `(fcut_hz, feed_db)` pair, or `None` when disabled.
    pub fn effective_params(&self) -> Option<(u32, f64)> {
        match self.preset {
            CrossfeedPreset::Off => None,
            CrossfeedPreset::Default => Some((700, 4.5)),
            CrossfeedPreset::ChuMoy => Some((700, 6.0)),
            CrossfeedPreset::JanMeier => Some((650, 9.5)),
            CrossfeedPreset::Custom => Some((
                self.fcut_hz.clamp(300, 2000),
                self.feed_db.clamp(1.0, 15.0),
            )),
        }
    }
}

/// Optional DSP settings (all skipped when `hard_bypass` is enabled).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DspConfig {
    /// Hard Bit-Perfect bypass switch overriding EQ, ReplayGain, Headroom, Convolution, Crossfeed, and Upsampling.
    pub hard_bypass: bool,
    pub upsampling: UpsamplingMode,
    pub filter_phase: FilterPhase,
    pub filter_roll_off: FilterRollOff,
    pub dither: DitherMode,
    pub replay_gain: ReplayGainMode,
    /// Digital headroom attenuation (`-6.0..=0.0 dB`) guarding against Inter-Sample Peaks (ISP).
    #[serde(default)]
    pub headroom_db: f64,
    /// Multi-stage DSD-to-PCM decimator configuration.
    #[serde(default)]
    pub dsd_pcm: DsdPcmConfig,
    /// Real-time PCM → DSD Sigma-Delta upsampling configuration.
    #[serde(default)]
    pub pcm_to_dsd: PcmToDsdConfig,
    /// Partitioned FFT Overlap-Save IR Convolution configuration.
    #[serde(default)]
    pub convolution: ConvolutionConfig,
    /// BS2B Headphone Crossfeed configuration.
    #[serde(default)]
    pub crossfeed: CrossfeedConfig,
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
            headroom_db: 0.0,
            dsd_pcm: DsdPcmConfig::default(),
            pcm_to_dsd: PcmToDsdConfig::default(),
            convolution: ConvolutionConfig::default(),
            crossfeed: CrossfeedConfig::default(),
            eq: EqConfig::default(),
        }
    }
}

fn default_unity_f32() -> f32 {
    1.0
}

/// Complete engine audio configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioConfig {
    /// Preferred WASAPI endpoint device ID (`None` = system default render device).
    pub device_id: Option<String>,
    /// Preferred ASIO driver ID (`asio:<CLSID>`, `None` = first detected ASIO driver).
    #[serde(default)]
    pub asio_device_id: Option<String>,
    pub output_mode: OutputMode,
    /// Target buffer duration in milliseconds (clamped 10..=200 ms).
    pub buffer_ms: u32,
    pub dsd_mode: DsdMode,
    /// Volume control strategy used in Exclusive / ASIO modes.
    #[serde(default)]
    pub volume_mode: VolumeMode,
    /// Linear volume (`0.0..=1.0`) used by Hardware or 64-bit Software volume in Exclusive/ASIO.
    #[serde(default = "default_unity_f32")]
    pub exclusive_volume_linear: f32,
    /// Software volume in linear scale `0.0..=1.0` (only applied in Shared Mode).
    pub shared_volume_linear: f32,
    /// RAM preloading settings for zero disk I/O jitter.
    #[serde(default)]
    pub memory_play: MemoryPlayConfig,
    pub dsp: DspConfig,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            device_id: None,
            asio_device_id: None,
            output_mode: OutputMode::WasapiExclusive,
            buffer_ms: 25,
            dsd_mode: DsdMode::DoP,
            volume_mode: VolumeMode::FixedFullScale,
            exclusive_volume_linear: 1.0,
            shared_volume_linear: 1.0,
            memory_play: MemoryPlayConfig::default(),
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
    /// Optional SACD ISO virtual track selectors.
    #[serde(default)]
    pub iso_area: Option<String>,
    #[serde(default)]
    pub iso_track_index: Option<u32>,
    #[serde(default)]
    pub iso_start_lsn: Option<u32>,
    #[serde(default)]
    pub iso_end_lsn: Option<u32>,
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
            iso_area: None,
            iso_track_index: None,
            iso_start_lsn: None,
            iso_end_lsn: None,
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
    /// Emitted immediately when a same-format gapless next track begins decoding into `ringbuf`
    /// (ahead of `TrackFinished`), letting `AppState` lock it and preload the track after it.
    GaplessCommitted { path: PathBuf },
    TrackFinished { path: PathBuf },
    SignalPathUpdated { signal_path: crate::audio::signal_path::SignalPath },
    ClipTelemetryUpdated { telemetry: ClipTelemetry },
    DeviceLost { device_id: String, reason: String },
    DevicesChanged,
    Notice { level: NoticeLevel, message: String },
    Error { message: String },
}
