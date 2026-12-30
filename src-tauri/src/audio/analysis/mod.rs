//! Real-time FFT spectrum analyzer and offline lossless spectrogram inspector.

pub mod fft;

pub use fft::{
    compute_offline_spectrogram, compute_offline_spectrogram_for_request, RealtimeFftAnalyzer,
    SpectrogramData, FFT_BANDS, FFT_SIZE,
};
