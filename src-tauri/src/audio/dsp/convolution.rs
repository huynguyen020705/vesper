//! Uniformly Partitioned FFT Overlap-Save Convolution Engine (`f64`).
//!
//! Supports `.wav` Impulse Responses loaded via `hound` (16/24/32-bit int & 32-bit float):
//! - Mono IR (1 ch): applied identically to L and R.
//! - Stereo IR (2 ch): independent L→L and R→R filtering.
//! - True-Stereo IR (4 ch): full 2×2 matrix (`LL`, `LR`, `RL`, `RR`) from REW/Acourate/AutoEQ.
//!
//! Automatically resamples the IR via `rubato::Fft<f64>` when its native sample rate differs
//! from the active playback sample rate. All FFT buffers are pre-allocated at construction time.

use std::path::Path;
use std::sync::Arc;

use hound::{SampleFormat as HoundSampleFormat, WavReader};
use rustfft::num_complex::Complex64;
use rustfft::{Fft, FftPlanner};

use crate::audio::dsp::resampler::VesperResampler;
use crate::audio::types::{AudioError, ConvolutionConfig, FilterPhase, FilterRollOff};

const PARTITION_SIZE: usize = 2048;
const FFT_SIZE: usize = PARTITION_SIZE * 2;

/// Metadata extracted when probing an impulse response `.wav` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrInfo {
    pub channels: u16,
    pub sample_rate: u32,
    pub frames: usize,
}

/// Reads an impulse response `.wav` file into planar normalized `f64` vectors.
pub fn load_ir_wav(path: &Path) -> Result<(Vec<Vec<f64>>, IrInfo), AudioError> {
    let reader = WavReader::open(path)
        .map_err(|e| AudioError::Dsp(format!("failed to open IR wav '{}': {e}", path.display())))?;
    let spec = reader.spec();
    let ch = spec.channels as usize;
    if !matches!(ch, 1 | 2 | 4) {
        return Err(AudioError::Dsp(format!(
            "unsupported IR channel count {ch} (expected 1=mono, 2=stereo, or 4=true-stereo)"
        )));
    }

    let mut interleaved = Vec::<f64>::new();
    match (spec.sample_format, spec.bits_per_sample) {
        (HoundSampleFormat::Float, 32) => {
            for s in reader.into_samples::<f32>() {
                let v = s.map_err(|e| AudioError::Dsp(format!("IR float decode error: {e}")))?;
                interleaved.push(v as f64);
            }
        }
        (HoundSampleFormat::Int, bits) => {
            let max_val = (1i64 << (bits.saturating_sub(1).max(1))) as f64;
            for s in reader.into_samples::<i32>() {
                let v = s.map_err(|e| AudioError::Dsp(format!("IR int decode error: {e}")))?;
                interleaved.push(v as f64 / max_val);
            }
        }
        _ => {
            return Err(AudioError::Dsp(format!(
                "unsupported IR WAV format ({:?} / {} bit)",
                spec.sample_format, spec.bits_per_sample
            )));
        }
    }

    let frames = interleaved.len() / ch;
    if frames == 0 {
        return Err(AudioError::Dsp("IR WAV file is empty".to_owned()));
    }

    let mut planar = vec![Vec::with_capacity(frames); ch];
    for frame in interleaved.chunks_exact(ch) {
        for (c, &s) in frame.iter().enumerate() {
            planar[c].push(s);
        }
    }

    Ok((
        planar,
        IrInfo {
            channels: ch as u16,
            sample_rate: spec.sample_rate,
            frames,
        },
    ))
}

/// Partitioned Overlap-Save `f64` convolution engine for stereo audio streams.
pub struct PartitionedConvolver {
    enabled: bool,
    true_stereo: bool,
    gain_linear: f64,
    num_partitions: usize,
    fft_fwd: Arc<dyn Fft<f64>>,
    fft_inv: Arc<dyn Fft<f64>>,
    /// Spectrum partitions: `ir_bins[matrix_idx][partition][bin]`.
    /// Matrix layout: 0=LL, 1=RR, (optional 2=LR, 3=RL for true-stereo).
    ir_bins: Vec<Vec<Vec<Complex64>>>,
    /// Frequency-domain delay line of input blocks for L (0) and R (1).
    fdl: [Vec<Vec<Complex64>>; 2],
    fdl_pos: usize,
    /// Overlap-save input ring blocks (size `FFT_SIZE`).
    in_buf: [Vec<f64>; 2],
    /// Accumulated output queue (interleaved L/R).
    out_fifo: [Vec<f64>; 2],
    out_read_idx: usize,
    in_fill: usize,
    /// Pre-allocated FFT scratch buffers (zero alloc during `process_interleaved`).
    fft_scratch: Vec<Complex64>,
    acc_buf: [Vec<Complex64>; 2],
}

impl PartitionedConvolver {
    /// Builds a convolver matching `target_rate` from `config` (auto-resampling IR if needed).
    pub fn from_config(config: &ConvolutionConfig, target_rate: u32) -> Result<Option<Self>, AudioError> {
        if !config.enabled {
            return Ok(None);
        }
        let Some(ref path_str) = config.ir_path else {
            return Ok(None);
        };
        let (mut planar, info) = load_ir_wav(Path::new(path_str))?;

        // Auto-resample IR if sample rates differ.
        if info.sample_rate != target_rate && info.sample_rate > 0 && target_rate > 0 {
            let mut resampled_planar = Vec::with_capacity(planar.len());
            for ch_vec in &planar {
                let mut r = VesperResampler::new(
                    info.sample_rate,
                    target_rate,
                    1,
                    FilterPhase::LinearPhase,
                    FilterRollOff::Steep,
                )?;
                let mut out = Vec::new();
                r.process_interleaved(ch_vec, &mut out)?;
                r.flush(&mut out)?;
                resampled_planar.push(out);
            }
            planar = resampled_planar;
        }

        let gain_linear = 10.0_f64.powf(config.gain_db.clamp(-12.0, 6.0) / 20.0);
        Ok(Some(Self::new_from_planar(&planar, gain_linear)))
    }

    /// Constructs a convolver directly from planar `f64` IR channels (1=mono, 2=stereo, 4=true-stereo).
    pub fn new_from_planar(planar: &[Vec<f64>], gain_linear: f64) -> Self {
        let mut planner = FftPlanner::<f64>::new();
        let fft_fwd = planner.plan_fft_forward(FFT_SIZE);
        let fft_inv = planner.plan_fft_inverse(FFT_SIZE);

        let ir_len = planar.iter().map(|v| v.len()).max().unwrap_or(1).max(1);
        let num_partitions = ir_len.div_ceil(PARTITION_SIZE);
        let true_stereo = planar.len() == 4;

        let build_partitions = |samples: &[f64]| -> Vec<Vec<Complex64>> {
            let mut parts = Vec::with_capacity(num_partitions);
            let inv_n = 1.0 / FFT_SIZE as f64;
            for p in 0..num_partitions {
                let mut buf = vec![Complex64::new(0.0, 0.0); FFT_SIZE];
                let start = p * PARTITION_SIZE;
                let end = (start + PARTITION_SIZE).min(samples.len());
                for (i, &s) in samples[start..end].iter().enumerate() {
                    buf[i] = Complex64::new(s * inv_n, 0.0);
                }
                fft_fwd.process(&mut buf);
                parts.push(buf);
            }
            parts
        };

        let ir_bins = match planar.len() {
            1 => {
                let ll = build_partitions(&planar[0]);
                vec![ll.clone(), ll]
            }
            2 => vec![build_partitions(&planar[0]), build_partitions(&planar[1])],
            _ => vec![
                build_partitions(&planar[0]), // LL
                build_partitions(&planar[3]), // RR
                build_partitions(&planar[1]), // LR
                build_partitions(&planar[2]), // RL
            ],
        };

        let fdl_l = vec![vec![Complex64::new(0.0, 0.0); FFT_SIZE]; num_partitions];
        let fdl_r = vec![vec![Complex64::new(0.0, 0.0); FFT_SIZE]; num_partitions];

        Self {
            enabled: true,
            true_stereo,
            gain_linear,
            num_partitions,
            fft_fwd,
            fft_inv,
            ir_bins,
            fdl: [fdl_l, fdl_r],
            fdl_pos: 0,
            in_buf: [vec![0.0; FFT_SIZE], vec![0.0; FFT_SIZE]],
            out_fifo: [Vec::with_capacity(PARTITION_SIZE * 2), Vec::with_capacity(PARTITION_SIZE * 2)],
            out_read_idx: 0,
            in_fill: 0,
            fft_scratch: vec![Complex64::new(0.0, 0.0); FFT_SIZE],
            acc_buf: [
                vec![Complex64::new(0.0, 0.0); FFT_SIZE],
                vec![Complex64::new(0.0, 0.0); FFT_SIZE],
            ],
        }
    }

    /// Processes interleaved stereo `f64` samples in place with zero heap allocation.
    pub fn process_in_place(&mut self, interleaved: &mut [f64], channels: usize) {
        if !self.enabled || channels != 2 {
            return;
        }
        for frame in interleaved.as_chunks_mut::<2>().0 {
            self.in_buf[0][PARTITION_SIZE + self.in_fill] = frame[0];
            self.in_buf[1][PARTITION_SIZE + self.in_fill] = frame[1];
            self.in_fill += 1;

            if self.out_read_idx < self.out_fifo[0].len() {
                frame[0] = self.out_fifo[0][self.out_read_idx] * self.gain_linear;
                frame[1] = self.out_fifo[1][self.out_read_idx] * self.gain_linear;
                self.out_read_idx += 1;
            } else {
                // Initial latency priming (first PARTITION_SIZE frames).
                frame[0] = 0.0;
                frame[1] = 0.0;
            }

            if self.in_fill == PARTITION_SIZE {
                self.process_partition();
                self.in_fill = 0;
            }
        }
    }

    fn process_partition(&mut self) {
        // 1. Forward FFT of both channels (overlap-save: [prev B | new B]).
        for ch in 0..2 {
            for (i, dst) in self.fft_scratch.iter_mut().enumerate() {
                *dst = Complex64::new(self.in_buf[ch][i], 0.0);
            }
            self.fft_fwd.process(&mut self.fft_scratch);
            self.fdl[ch][self.fdl_pos].copy_from_slice(&self.fft_scratch);
            // Slide second half down to first half for next overlap-save block.
            self.in_buf[ch].copy_within(PARTITION_SIZE..FFT_SIZE, 0);
        }

        // 2. Frequency-domain multiply-accumulate across all partitions.
        self.acc_buf[0].fill(Complex64::new(0.0, 0.0));
        self.acc_buf[1].fill(Complex64::new(0.0, 0.0));

        for p in 0..self.num_partitions {
            let slot = (self.fdl_pos + self.num_partitions - p) % self.num_partitions;
            let x_l = &self.fdl[0][slot];
            let x_r = &self.fdl[1][slot];
            let h_ll = &self.ir_bins[0][p];
            let h_rr = &self.ir_bins[1][p];

            for k in 0..FFT_SIZE {
                self.acc_buf[0][k] += x_l[k] * h_ll[k];
                self.acc_buf[1][k] += x_r[k] * h_rr[k];
            }
            if self.true_stereo {
                let h_lr = &self.ir_bins[2][p];
                let h_rl = &self.ir_bins[3][p];
                for k in 0..FFT_SIZE {
                    self.acc_buf[0][k] += x_r[k] * h_rl[k];
                    self.acc_buf[1][k] += x_l[k] * h_lr[k];
                }
            }
        }

        self.fdl_pos = (self.fdl_pos + 1) % self.num_partitions;

        // 3. Inverse FFT and keep valid second half (discard cyclic wrap first half).
        self.out_fifo[0].clear();
        self.out_fifo[1].clear();
        for ch in 0..2 {
            self.fft_inv.process(&mut self.acc_buf[ch]);
            for i in PARTITION_SIZE..FFT_SIZE {
                self.out_fifo[ch].push(self.acc_buf[ch][i].re);
            }
        }
        self.out_read_idx = 0;
    }

    /// Clears overlap buffers and frequency delay line after seeking.
    pub fn reset(&mut self) {
        for ch in 0..2 {
            self.in_buf[ch].fill(0.0);
            self.out_fifo[ch].clear();
            for part in &mut self.fdl[ch] {
                part.fill(Complex64::new(0.0, 0.0));
            }
        }
        self.fdl_pos = 0;
        self.in_fill = 0;
        self.out_read_idx = 0;
    }
}
