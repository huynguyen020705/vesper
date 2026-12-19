//! Core native audio engine for Vesper.
//!
//! Modules:
//! - [`types`]: Shared audio types, configuration structs, and error hierarchy.
//! - [`signal_path`]: Real-time Signal Path Inspector classification and node builder.
//! - [`decoder`]: Symphonia + Opus, native DSD (`.dsf`/`.dff` DoP/PCM), and `.cue` parser.
//! - [`dsp`]: Hard Bit-Perfect bypass, ReplayGain, 10-band biquad EQ, Rubato Sinc resampler, and TPDF dither.
//! - [`output`]: Windows WASAPI Exclusive (Event-Driven) / Shared fallback + hot-unplug monitor.
//! - [`analysis`]: Real-time `rustfft` spectrum analyzer and offline spectrogram inspector.
//! - [`engine`]: Lock-free multi-threaded orchestrator with gapless pre-loading.

pub mod analysis;
pub mod decoder;
pub mod dsp;
pub mod engine;
pub mod memory_play;
pub mod output;
pub mod signal_path;
pub mod types;

pub use engine::{AudioEngine, EngineSnapshot};
pub use signal_path::{SignalNode, SignalPath, SignalQuality};
pub use types::{
    AudioConfig, AudioEngineEvent, AudioError, AudioFormat, ClipTelemetry, CodecKind,
    ConvolutionConfig, CrossfeedConfig, CrossfeedPreset, DitherMode, DsdMode, DsdPcmConfig,
    DspConfig, EqBand, EqConfig, EqFilterType, FilterPhase, FilterRollOff, MemoryPlayConfig,
    NoticeLevel, OutputMode, PcmToDsdConfig, PcmToDsdOrder, PcmToDsdRate, PlaybackState,
    ReplayGainMode, SampleFormat, StreamFormatDescriptor, TrackRequest, UpsamplingMode, VolumeMode,
};
