//! `rustfft 6.4` real-time 2048-pt Hann-windowed spectrum analyzer (64 log bands)
//! and offline full-track Spectrogram Inspector for lossless authenticity checks.

use std::f32::consts::PI;
use std::path::Path;
use std::sync::Arc;

use ringbuf::traits::Consumer;
use ringbuf::HeapCons;
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use serde::{Deserialize, Serialize};

use crate::audio::decoder::open_decoder;
use crate::audio::types::{AudioError, DsdMode, TrackRequest};

/// FFT window size for real-time spectrum analysis.
pub const FFT_SIZE: usize = 2048;
/// Number of logarithmically spaced frequency bars emitted to the UI.
pub const FFT_BANDS: usize = 64;

/// Real-time spectrum analyzer consuming mono `f32` samples from a lock-free ring buffer.
pub struct RealtimeFftAnalyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    ring_window: Vec<f32>,
    write_pos: usize,
    spectrum: Vec<Complex<f32>>,
    smoothed: [f32; FFT_BANDS],
    band_edges: Vec<(usize, usize)>,
    sample_rate: u32,
}

impl RealtimeFftAnalyzer {
    /// Creates a new analyzer tuned for `sample_rate`.
    pub fn new(sample_rate: u32) -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / (FFT_SIZE - 1) as f32).cos()))
            .collect();
        let band_edges = build_log_band_edges(sample_rate.max(8_000), FFT_SIZE, FFT_BANDS);
        Self {
            fft,
            window,
            ring_window: vec![0.0f32; FFT_SIZE],
            write_pos: 0,
            spectrum: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            smoothed: [0.0f32; FFT_BANDS],
            band_edges,
            sample_rate: sample_rate.max(8_000),
        }
    }

    /// Recomputes logarithmic frequency bin boundaries when sample rate changes.
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = sample_rate.max(8_000);
        if sr != self.sample_rate {
            self.sample_rate = sr;
            self.band_edges = build_log_band_edges(sr, FFT_SIZE, FFT_BANDS);
        }
    }

    /// Feeds raw mono `f32` samples directly (also usable by tests).
    pub fn push_samples(&mut self, samples: &[f32]) {
        for &s in samples {
            self.ring_window[self.write_pos] = s;
            self.write_pos = (self.write_pos + 1) % FFT_SIZE;
        }
    }

    /// Drains all available samples from a lock-free `ringbuf` tap and computes 64 `u8` bars.
    pub fn poll_from_ringbuf(&mut self, cons: &mut HeapCons<f32>, out: &mut [u8; FFT_BANDS]) {
        let mut tmp = [0.0f32; 512];
        loop {
            let n = cons.pop_slice(&mut tmp);
            if n == 0 {
                break;
            }
            self.push_samples(&tmp[..n]);
        }
        self.compute_bands(out);
    }

    /// Runs the 2048-pt Hann-windowed FFT and fills `out` with dB-scaled magnitudes (`0..=255`).
    pub fn compute_bands(&mut self, out: &mut [u8; FFT_BANDS]) {
        // Factor 2 for single-sided spectrum × factor 2 for Hann window coherent gain (0.5).
        let norm = 4.0 / FFT_SIZE as f32;
        for (i, slot) in self.spectrum.iter_mut().enumerate() {
            let idx = (self.write_pos + i) % FFT_SIZE;
            slot.re = self.ring_window[idx] * self.window[i];
            slot.im = 0.0;
        }

        self.fft.process(&mut self.spectrum);

        for (b, &(start, end)) in self.band_edges.iter().enumerate() {
            let mut max_mag = 0.0f32;
            for bin in &self.spectrum[start..end] {
                let mag = bin.norm() * norm;
                if mag > max_mag {
                    max_mag = mag;
                }
            }
            let db = 20.0 * max_mag.max(1e-5).log10();
            // Map -84 dB .. 0 dB -> 0.0 .. 1.0
            let target = ((db + 84.0) / 84.0).clamp(0.0, 1.0);
            // Fast attack, smooth exponential decay.
            let prev = self.smoothed[b];
            self.smoothed[b] = if target >= prev {
                prev + (target - prev) * 0.65
            } else {
                prev * 0.82 + target * 0.18
            };
            out[b] = (self.smoothed[b] * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    /// Returns the dominant frequency bin center in Hz for the most recent `ring_window`.
    pub fn dominant_frequency_hz(&mut self) -> f32 {
        for (i, slot) in self.spectrum.iter_mut().enumerate() {
            let idx = (self.write_pos + i) % FFT_SIZE;
            slot.re = self.ring_window[idx] * self.window[i];
            slot.im = 0.0;
        }
        self.fft.process(&mut self.spectrum);

        let mut best_bin = 1usize;
        let mut best_mag = 0.0f32;
        for (i, c) in self.spectrum.iter().enumerate().take(FFT_SIZE / 2).skip(1) {
            let mag = c.norm_sqr();
            if mag > best_mag {
                best_mag = mag;
                best_bin = i;
            }
        }
        (best_bin as f32 * self.sample_rate as f32) / FFT_SIZE as f32
    }
}

/// Offline full-track spectrogram matrix (column-major: `col * height + row`, row 0 = 0 Hz).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpectrogramData {
    pub width: usize,
    pub height: usize,
    pub sample_rate: u32,
    pub duration_ms: u64,
    /// Estimated effective high-frequency cutoff (Hz) to help identify fake/transcoded lossless files.
    pub cutoff_hz: u32,
    /// Quantized dB intensities (`0..=255`), length = `width * height`.
    pub bins: Vec<u8>,
}

/// Computes an offline spectrogram image for Inspect Spectrogram mode on a standalone file.
pub fn compute_offline_spectrogram(
    path: &Path,
    width_cols: usize,
    height_bins: usize,
) -> Result<SpectrogramData, AudioError> {
    let req = TrackRequest::from_path(path);
    compute_offline_spectrogram_for_request(&req, width_cols, height_bins)
}

/// Computes an offline spectrogram image respecting `.cue` and SACD `.iso` virtual track bounds.
pub fn compute_offline_spectrogram_for_request(
    req: &TrackRequest,
    width_cols: usize,
    height_bins: usize,
) -> Result<SpectrogramData, AudioError> {
    let width = width_cols.clamp(16, 1024);
    let height = height_bins.clamp(16, 512);

    let mut decoder = open_decoder(req, DsdMode::Pcm)?;
    let fmt = decoder.format().clone();
    let ch = fmt.channels.max(1) as usize;
    let inv_ch = 1.0 / ch as f64;

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);
    let window: Vec<f32> = (0..FFT_SIZE)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / (FFT_SIZE - 1) as f32).cos()))
        .collect();
    let mut spectrum = vec![Complex::new(0.0, 0.0); FFT_SIZE];
    let mut bins = vec![0u8; width * height];
    let mut col_energy = vec![0.0f64; width];

    // Factor 2 for single-sided spectrum × factor 2 for Hann window coherent gain (0.5).
    let norm = 4.0 / FFT_SIZE as f32;
    let nyquist_bins = FFT_SIZE / 2;

    let mut process_col = |col: usize, slice: &[f32]| {
        for (i, slot) in spectrum.iter_mut().enumerate() {
            let s = slice.get(i).copied().unwrap_or(0.0);
            slot.re = s * window[i];
            slot.im = 0.0;
        }
        fft.process(&mut spectrum);

        let mut broadband = 0.0f64;
        for row in 0..height {
            let b0 = (row * nyquist_bins) / height;
            let b1 = (((row + 1) * nyquist_bins) / height)
                .max(b0 + 1)
                .min(nyquist_bins);
            let mut max_mag = 0.0f32;
            for c in &spectrum[b0..b1] {
                let m = c.norm() * norm;
                if m > max_mag {
                    max_mag = m;
                }
            }
            let db = 20.0 * max_mag.max(1e-5).log10();
            let norm_u8 = (((db + 96.0) / 96.0).clamp(0.0, 1.0) * 255.0).round() as u8;
            bins[col * height + row] = norm_u8;
            broadband += max_mag as f64;
        }
        col_energy[col] = broadband;
    };

    let mut f64_buf = Vec::new();
    let mut i32_buf = Vec::new();
    let mut total_decoded_frames = 0u64;

    if let Some(expected_frames) = fmt.total_frames
        && expected_frames > 0
    {
        // Streaming sliding-window pass (~1-2 MB RAM max, covers 100% of long/384 kHz tracks).
        let step = (expected_frames as f64 / width as f64).max(1.0);
        let mut slide = Vec::<f32>::with_capacity(FFT_SIZE * 4);
        let mut slide_base = 0usize;
        let mut next_col = 0usize;

        loop {
            let n = decoder.decode_next(&mut f64_buf, &mut i32_buf)?;
            if n == 0 {
                break;
            }
            total_decoded_frames += n as u64;
            for frame in f64_buf.chunks_exact(ch) {
                let sum: f64 = frame.iter().copied().sum();
                slide.push((sum * inv_ch) as f32);
            }

            while next_col < width {
                let target = (next_col as f64 * step) as usize;
                if target < slide_base {
                    process_col(next_col, &slide);
                    next_col += 1;
                    continue;
                }
                let rel = target - slide_base;
                if rel + FFT_SIZE <= slide.len() {
                    process_col(next_col, &slide[rel..rel + FFT_SIZE]);
                    next_col += 1;
                } else {
                    break;
                }
            }

            if next_col < width {
                let next_target = (next_col as f64 * step) as usize;
                if next_target > slide_base {
                    let drop_n = (next_target - slide_base).min(slide.len());
                    slide.drain(..drop_n);
                    slide_base += drop_n;
                }
            } else {
                // All requested columns have already been computed.
                break;
            }
        }

        if total_decoded_frames == 0 {
            return Err(AudioError::Decode("no audio samples to analyze".to_owned()));
        }

        while next_col < width {
            let target = ((next_col as f64 * step) as usize)
                .min(total_decoded_frames.saturating_sub(1) as usize);
            let rel = target.saturating_sub(slide_base);
            if rel < slide.len() {
                process_col(next_col, &slide[rel..]);
            } else {
                process_col(next_col, &[]);
            }
            next_col += 1;
        }
    } else {
        // Unknown duration fallback: bounded buffer returning actual analyzed duration.
        let max_frames = (fmt.sample_rate as usize * 600).min(16_000_000);
        let mut mono = Vec::<f32>::new();
        while mono.len() < max_frames {
            let n = decoder.decode_next(&mut f64_buf, &mut i32_buf)?;
            if n == 0 {
                break;
            }
            total_decoded_frames += n as u64;
            for frame in f64_buf.chunks_exact(ch) {
                let sum: f64 = frame.iter().copied().sum();
                mono.push((sum * inv_ch) as f32);
                if mono.len() >= max_frames {
                    break;
                }
            }
        }
        if mono.is_empty() {
            return Err(AudioError::Decode("no audio samples to analyze".to_owned()));
        }
        let step = (mono.len() as f64 / width as f64).max(1.0);
        for col in 0..width {
            let start = ((col as f64 * step) as usize).min(mono.len().saturating_sub(1));
            process_col(col, &mono[start..]);
        }
    }

    let duration_ms = match fmt.total_frames {
        Some(f) if f > 0 => (f * 1000) / fmt.sample_rate.max(1) as u64,
        _ => (total_decoded_frames * 1000) / fmt.sample_rate.max(1) as u64,
    };

    // Estimate effective cutoff from the top 20% highest-energy columns so quiet
    // classical/acoustic passages do not pull the estimated cutoff artificially low.
    let mut ranked_cols: Vec<usize> = (0..width).collect();
    ranked_cols.sort_by(|&a, &b| {
        col_energy[b]
            .partial_cmp(&col_energy[a])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let top_k = (width / 5).max(1).min(width);
    let active_cols = &ranked_cols[..top_k];

    let mut row_active_mean = vec![0.0f64; height];
    let mut peak_mean = 0.0f64;
    for (row, slot) in row_active_mean.iter_mut().enumerate() {
        let sum: f64 = active_cols
            .iter()
            .map(|&col| bins[col * height + row] as f64)
            .sum();
        let mean = sum / top_k as f64;
        *slot = mean;
        if mean > peak_mean {
            peak_mean = mean;
        }
    }

    let threshold = (peak_mean - (55.0 / 96.0 * 255.0)).max(24.0);
    let highest_row = row_active_mean
        .iter()
        .enumerate()
        .rev()
        .find(|(_, e)| **e >= threshold)
        .map(|(r, _)| r + 1)
        .unwrap_or(0);
    let nyquist_hz = fmt.sample_rate / 2;
    let cutoff_hz = ((highest_row as u64 * nyquist_hz as u64) / height as u64) as u32;

    Ok(SpectrogramData {
        width,
        height,
        sample_rate: fmt.sample_rate,
        duration_ms,
        cutoff_hz,
        bins,
    })
}

fn build_log_band_edges(sample_rate: u32, fft_size: usize, bands: usize) -> Vec<(usize, usize)> {
    let min_hz = 20.0_f64;
    let max_hz = (sample_rate as f64 * 0.5).max(min_hz * 2.0);
    let nyquist_bins = fft_size / 2;
    let bin_hz = sample_rate as f64 / fft_size as f64;
    let ratio = (max_hz / min_hz).powf(1.0 / bands as f64);

    let mut edges = Vec::with_capacity(bands);
    for i in 0..bands {
        let f0 = min_hz * ratio.powi(i as i32);
        let f1 = min_hz * ratio.powi(i as i32 + 1);
        let b0 = (f0 / bin_hz).floor().max(1.0) as usize;
        let b1 = (f1 / bin_hz).ceil().max((b0 + 1) as f64) as usize;
        let clamped0 = b0.min(nyquist_bins.saturating_sub(1));
        let clamped1 = b1.min(nyquist_bins).max(clamped0 + 1);
        edges.push((clamped0, clamped1));
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{SampleFormat as HoundFormat, WavSpec, WavWriter};

    #[test]
    fn offline_spectrogram_respects_cue_virtual_track_range() {
        let path = std::env::temp_dir().join(format!(
            "vesper_spec_cue_{}.wav",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let sr = 44_100u32;
        let spec = WavSpec {
            channels: 1,
            sample_rate: sr,
            bits_per_sample: 16,
            sample_format: HoundFormat::Int,
        };
        let mut w = WavWriter::create(&path, spec).expect("create wav");
        // Track 1 (0..1s): 1 kHz; Track 2 (1..2s): 10 kHz.
        for i in 0..sr {
            let s = (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / sr as f64).sin() * 20_000.0;
            w.write_sample(s as i16).expect("write t1");
        }
        for i in 0..sr {
            let s = (2.0 * std::f64::consts::PI * 10_000.0 * i as f64 / sr as f64).sin() * 20_000.0;
            w.write_sample(s as i16).expect("write t2");
        }
        w.finalize().expect("finalize");

        let mut req_t2 = TrackRequest::from_path(&path);
        req_t2.start_frame = Some(sr as u64);
        req_t2.end_frame = Some((sr * 2) as u64);

        let data = compute_offline_spectrogram_for_request(&req_t2, 32, 64)
            .expect("spectrogram t2");
        let _ = std::fs::remove_file(&path);

        // Sum energy per frequency row across columns; peak row should sit near 10 kHz, not 1 kHz.
        let mut row_totals = vec![0u64; data.height];
        for col in 0..data.width {
            for row in 0..data.height {
                row_totals[row] += data.bins[col * data.height + row] as u64;
            }
        }
        let peak_row = row_totals
            .iter()
            .enumerate()
            .max_by_key(|(_, v)| *v)
            .map(|(r, _)| r)
            .unwrap_or(0);
        let peak_hz = (peak_row as f64 + 0.5) * (sr as f64 / 2.0) / data.height as f64;
        assert!(
            (peak_hz - 10_000.0).abs() < 1_000.0,
            "expected Track 2 dominant frequency near 10 kHz, got {peak_hz:.0} Hz (row {peak_row})"
        );
    }

    #[test]
    fn offline_spectrogram_cutoff_handles_quiet_intro_and_outro() {
        let path = std::env::temp_dir().join(format!(
            "vesper_spec_cutoff_{}.wav",
            std::process::id()
        ));
        let sr = 44_100u32;
        let spec = WavSpec {
            channels: 1,
            sample_rate: sr,
            bits_per_sample: 16,
            sample_format: HoundFormat::Int,
        };
        let mut w = WavWriter::create(&path, spec).expect("create wav");
        // 4s silent intro, 1s 10 kHz tone, 4s silent outro (89% silence!).
        for _ in 0..(sr * 4) {
            w.write_sample(0i16).expect("write silence");
        }
        for i in 0..sr {
            let s = (2.0 * std::f64::consts::PI * 10_000.0 * i as f64 / sr as f64).sin() * 20_000.0;
            w.write_sample(s as i16).expect("write tone");
        }
        for _ in 0..(sr * 4) {
            w.write_sample(0i16).expect("write silence");
        }
        w.finalize().expect("finalize");

        let data = compute_offline_spectrogram(&path, 64, 64).expect("spectrogram");
        let _ = std::fs::remove_file(&path);
        assert!(
            data.cutoff_hz >= 9_000 && data.cutoff_hz <= 12_000,
            "expected cutoff near 10 kHz despite quiet passages, got {} Hz",
            data.cutoff_hz
        );
        assert!(data.duration_ms >= 8_900);
    }
}
