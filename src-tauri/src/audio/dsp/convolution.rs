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
    ir_len: usize,
    has_processed: bool,
    /// Leading overlap-save latency zero frames to discard so output aligns at frame 0.
    delay_to_skip: usize,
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
            let rate_scale = info.sample_rate as f64 / target_rate as f64;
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
                // Preserve discrete impulse sum (unity DC gain) after sample-rate conversion.
                for s in &mut out {
                    *s *= rate_scale;
                }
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
            ir_len,
            has_processed: false,
            delay_to_skip: PARTITION_SIZE,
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

    /// Updates linear compensation gain live without reloading the IR or resetting delay state.
    pub fn set_gain_linear(&mut self, gain_linear: f64) {
        self.gain_linear = gain_linear;
    }

    /// Processes interleaved stereo `f64` samples in place with zero heap allocation.
    ///
    /// Note: retains raw `PARTITION_SIZE` overlap-save latency; prefer [`Self::process_interleaved`]
    /// for delay-compensated streaming aligned at frame 0.
    pub fn process_in_place(&mut self, interleaved: &mut [f64], channels: usize) {
        if !self.enabled || channels != 2 || interleaved.is_empty() {
            return;
        }
        self.has_processed = true;
        for frame in interleaved.as_chunks_mut::<2>().0 {
            let [l, r] = self.step_frame(frame[0], frame[1]);
            frame[0] = l;
            frame[1] = r;
        }
    }

    /// Processes interleaved stereo `f64` samples and appends delay-compensated frames to `out`.
    ///
    /// Drops the initial `PARTITION_SIZE` overlap-save latency frames so output matches linear
    /// convolution starting cleanly at frame 0.
    pub fn process_interleaved(&mut self, input: &[f64], out: &mut Vec<f64>, channels: usize) {
        out.clear();
        if !self.enabled || channels != 2 {
            out.extend_from_slice(input);
            return;
        }
        if input.is_empty() {
            return;
        }
        self.has_processed = true;
        out.reserve(input.len());
        for frame in input.as_chunks::<2>().0 {
            let [l, r] = self.step_frame(frame[0], frame[1]);
            if self.delay_to_skip > 0 {
                self.delay_to_skip -= 1;
            } else {
                out.push(l);
                out.push(r);
            }
        }
    }

    #[inline]
    fn step_frame(&mut self, in_l: f64, in_r: f64) -> [f64; 2] {
        self.in_buf[0][PARTITION_SIZE + self.in_fill] = in_l;
        self.in_buf[1][PARTITION_SIZE + self.in_fill] = in_r;
        self.in_fill += 1;

        let (out_l, out_r) = if self.out_read_idx < self.out_fifo[0].len() {
            let l = self.out_fifo[0][self.out_read_idx] * self.gain_linear;
            let r = self.out_fifo[1][self.out_read_idx] * self.gain_linear;
            self.out_read_idx += 1;
            (l, r)
        } else {
            (0.0, 0.0)
        };

        if self.in_fill == PARTITION_SIZE {
            self.process_partition();
            self.in_fill = 0;
        }
        [out_l, out_r]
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

    /// Flushes the remaining overlap-save partition latency and IR decay tail (delay-compensated),
    /// appending to `out`, then resets internal state.
    pub fn flush(&mut self, out: &mut Vec<f64>, channels: usize) {
        if !self.enabled || channels != 2 || !self.has_processed {
            return;
        }
        let tail_frames = PARTITION_SIZE + self.ir_len.saturating_sub(1);
        out.reserve(tail_frames * 2);
        for _ in 0..tail_frames {
            let [l, r] = self.step_frame(0.0, 0.0);
            if self.delay_to_skip > 0 {
                self.delay_to_skip -= 1;
            } else {
                out.push(l);
                out.push(r);
            }
        }
        self.reset();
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
        self.delay_to_skip = PARTITION_SIZE;
        self.has_processed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct_convolve(x: &[f64], h: &[f64]) -> Vec<f64> {
        let mut y = vec![0.0_f64; x.len()];
        for n in 0..x.len() {
            let mut acc = 0.0_f64;
            for (k, &hk) in h.iter().enumerate() {
                if n >= k {
                    acc += x[n - k] * hk;
                }
            }
            y[n] = acc;
        }
        y
    }

    fn make_test_stereo(frames: usize) -> Vec<f64> {
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f64;
            out.push(0.4 * (t * 0.071).sin() + 0.15 * (t * 0.233).cos());
            out.push(-0.35 * (t * 0.097).cos() + 0.2 * (t * 0.191).sin());
        }
        out
    }

    #[test]
    fn partitioned_matches_direct_stereo_convolution() {
        let ir_l = vec![0.5, -0.25, 0.125, 0.0625, -0.04, 0.02, 0.01];
        let ir_r = vec![0.3, 0.2, -0.15, 0.1, -0.05, 0.03];
        let gain = 0.8;
        let frames = PARTITION_SIZE * 4;
        let input = make_test_stereo(frames);
        let in_l: Vec<f64> = input.iter().step_by(2).copied().collect();
        let in_r: Vec<f64> = input.iter().skip(1).step_by(2).copied().collect();
        let ref_l = direct_convolve(&in_l, &ir_l);
        let ref_r = direct_convolve(&in_r, &ir_r);

        let mut conv = PartitionedConvolver::new_from_planar(&[ir_l, ir_r], gain);
        let mut out = input.clone();
        conv.process_in_place(&mut out, 2);

        let mut max_err = 0.0_f64;
        let valid_frames = frames - PARTITION_SIZE;
        for i in 0..valid_frames {
            let out_idx = i + PARTITION_SIZE;
            let el = (out[out_idx * 2] - ref_l[i] * gain).abs();
            let er = (out[out_idx * 2 + 1] - ref_r[i] * gain).abs();
            max_err = max_err.max(el).max(er);
        }
        assert!(max_err < 1e-12, "stereo convolution max_err={max_err:e}");
    }

    #[test]
    fn partitioned_matches_direct_true_stereo_convolution() {
        let ir_ll = vec![0.5, -0.1, 0.05];
        let ir_lr = vec![0.2, 0.08, -0.03];
        let ir_rl = vec![-0.15, 0.06, 0.02];
        let ir_rr = vec![0.45, 0.12, -0.04];
        let frames = PARTITION_SIZE * 3;
        let input = make_test_stereo(frames);
        let in_l: Vec<f64> = input.iter().step_by(2).copied().collect();
        let in_r: Vec<f64> = input.iter().skip(1).step_by(2).copied().collect();

        let ll = direct_convolve(&in_l, &ir_ll);
        let rl = direct_convolve(&in_r, &ir_rl);
        let rr = direct_convolve(&in_r, &ir_rr);
        let lr = direct_convolve(&in_l, &ir_lr);

        let mut conv =
            PartitionedConvolver::new_from_planar(&[ir_ll, ir_lr, ir_rl, ir_rr], 1.0);
        let mut out = input.clone();
        conv.process_in_place(&mut out, 2);

        let mut max_err = 0.0_f64;
        for i in 0..(frames - PARTITION_SIZE) {
            let out_idx = i + PARTITION_SIZE;
            let el = (out[out_idx * 2] - (ll[i] + rl[i])).abs();
            let er = (out[out_idx * 2 + 1] - (rr[i] + lr[i])).abs();
            max_err = max_err.max(el).max(er);
        }
        assert!(max_err < 1e-12, "true-stereo convolution max_err={max_err:e}");
    }

    #[test]
    fn reset_clears_overlap_and_fdl() {
        let ir = vec![vec![0.7, -0.2, 0.1]];
        let mut conv = PartitionedConvolver::new_from_planar(&ir, 1.0);
        let mut warm = make_test_stereo(PARTITION_SIZE * 2 + 37);
        conv.process_in_place(&mut warm, 2);
        conv.reset();

        let mut fresh = PartitionedConvolver::new_from_planar(&ir, 1.0);
        let mut a = make_test_stereo(PARTITION_SIZE * 2);
        let mut b = a.clone();
        conv.process_in_place(&mut a, 2);
        fresh.process_in_place(&mut b, 2);
        assert_eq!(a, b);
    }

    #[test]
    fn flush_emits_full_impulse_tail_without_truncation() {
        let mut ir_l = vec![0.0_f64; 600];
        let mut ir_r = vec![0.0_f64; 600];
        for (i, v) in ir_l.iter_mut().enumerate() {
            *v = (-(i as f64) / 140.0).exp() * (i as f64 * 0.13).cos() * 0.5;
        }
        for (i, v) in ir_r.iter_mut().enumerate() {
            *v = (-(i as f64) / 180.0).exp() * (i as f64 * 0.09).sin() * 0.4;
        }
        let gain = 0.75;
        let frames = 1024;
        let input = make_test_stereo(frames);
        let in_l: Vec<f64> = input.iter().step_by(2).copied().collect();
        let in_r: Vec<f64> = input.iter().skip(1).step_by(2).copied().collect();

        // Full linear reference convolution length = frames + ir_len - 1.
        let full_len = frames + ir_l.len() - 1;
        let mut padded_l = in_l;
        let mut padded_r = in_r;
        padded_l.resize(full_len, 0.0);
        padded_r.resize(full_len, 0.0);
        let ref_l = direct_convolve(&padded_l, &ir_l);
        let ref_r = direct_convolve(&padded_r, &ir_r);

        let mut conv = PartitionedConvolver::new_from_planar(&[ir_l, ir_r], gain);
        let mut stream_out = Vec::new();
        conv.process_interleaved(&input, &mut stream_out, 2);
        conv.flush(&mut stream_out, 2);

        // With PARTITION_SIZE startup latency compensated, length == N_in + ir_len - 1
        // and output aligns with linear reference starting right at index 0.
        assert_eq!(stream_out.len(), full_len * 2);
        let mut max_err = 0.0_f64;
        for i in 0..full_len {
            let el = (stream_out[i * 2] - ref_l[i] * gain).abs();
            let er = (stream_out[i * 2 + 1] - ref_r[i] * gain).abs();
            max_err = max_err.max(el).max(er);
        }
        assert!(max_err < 1e-12, "convolver flush tail max_err={max_err:e}");
    }

    #[test]
    fn convolution_ir_resample_preserves_unity_dc_gain() {
        use hound::{SampleFormat as Hsf, WavSpec, WavWriter};

        let cases = [(44_100u32, 88_200u32), (44_100, 176_400), (96_000, 44_100)];
        for (ir_rate, target_rate) in cases {
            let ir_path = std::env::temp_dir().join(format!(
                "vesper_conv_dc_{ir_rate}_to_{target_rate}_{}.wav",
                std::process::id()
            ));
            let spec = WavSpec {
                channels: 1,
                sample_rate: ir_rate,
                bits_per_sample: 32,
                sample_format: Hsf::Float,
            };
            let mut writer = WavWriter::create(&ir_path, spec).expect("create temp ir wav");
            // Unity-gain 5-tap moving-average low-pass IR (sum == 1.0) centered so
            // linear-phase resampling keeps both symmetric wings without boundary truncation.
            for i in 0..256 {
                let v = if (125..130).contains(&i) { 0.2_f32 } else { 0.0_f32 };
                writer.write_sample(v).expect("write ir sample");
            }
            writer.finalize().expect("finalize ir wav");

            let cfg = ConvolutionConfig {
                enabled: true,
                ir_path: Some(ir_path.to_string_lossy().into_owned()),
                gain_db: 0.0,
                ir_channels: 1,
                ir_sample_rate: ir_rate,
                ir_frames: 256,
            };
            let mut conv = PartitionedConvolver::from_config(&cfg, target_rate)
                .expect("build convolver")
                .expect("convolver enabled");

            let total_frames = PARTITION_SIZE * 6;
            let dc_in = vec![0.5_f64; total_frames * 2];
            let mut out = Vec::new();
            conv.process_interleaved(&dc_in, &mut out, 2);
            let _ = std::fs::remove_file(&ir_path);

            let mid_start = (out.len() / 2) & !1;
            let avg_out = out[mid_start..].iter().step_by(2).copied().sum::<f64>()
                / ((out.len() - mid_start) / 2) as f64;
            let gain_db = 20.0 * (avg_out / 0.5).abs().log10();
            assert!(
                gain_db.abs() <= 0.05,
                "IR resample {ir_rate}->{target_rate} DC gain drift: {gain_db:.4} dB"
            );
        }
    }
}
