//! Complete DSP pipeline combining Headroom (ISP guard), ReplayGain, 10-band EQ,
//! Rubato FFT resampling, de-zippered 64-bit float volume, TPDF dithering,
//! real-time peak/clip detection, and hard Bit-Perfect integer/DSD packing.

pub mod bypass;
pub mod convolution;
pub mod crossfeed;
pub mod dither;
pub mod dsd_modulator;
pub mod eq;
pub mod replaygain;
pub mod resampler;

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use crate::audio::dsp::convolution::PartitionedConvolver;
use crate::audio::dsp::crossfeed::Bs2bCrossfeed;
use crate::audio::dsp::dither::TpdfDither;
use crate::audio::dsp::dsd_modulator::SigmaDeltaModulator;
use crate::audio::dsp::eq::ParametricEq;
use crate::audio::dsp::replaygain::compute_replaygain_linear;
use crate::audio::dsp::resampler::VesperResampler;
use crate::audio::types::{
    AudioConfig, AudioError, AudioFormat, OutputMode, SampleFormat, StreamFormatDescriptor,
    TrackRequest, VolumeMode,
};

/// Shared lock-free meter & live volume handles wired into [`DspPipeline`].
#[derive(Clone)]
pub struct DspLiveHandles {
    /// Target linear gain (`f32::to_bits()`) for 64-bit dithered software volume.
    pub exclusive_volume_bits: Arc<AtomicU32>,
    /// Cumulative clipped-sample count (`|sample| >= 1.0`) after DSP/volume.
    pub clip_count: Arc<AtomicU64>,
    /// Peak hold magnitude in dBFS (`f32::to_bits()`, initialized to `-120.0`).
    pub peak_dbfs_bits: Arc<AtomicU32>,
}

impl Default for DspLiveHandles {
    fn default() -> Self {
        Self {
            exclusive_volume_bits: Arc::new(AtomicU32::new(1.0_f32.to_bits())),
            clip_count: Arc::new(AtomicU64::new(0)),
            peak_dbfs_bits: Arc::new(AtomicU32::new((-120.0_f32).to_bits())),
        }
    }
}

/// Orchestrates audio processing between decoder output and wire-format bytes.
pub struct DspPipeline {
    bypass_active: bool,
    hard_bypass: bool,
    source_sample_rate: u32,
    source_bit_depth: u16,
    wire_format: StreamFormatDescriptor,
    sample_format: SampleFormat,
    in_channels: usize,
    out_channels: usize,
    headroom_linear: f64,
    replay_gain_linear: f64,
    sw_volume_enabled: bool,
    sw_volume_current: f64,
    sw_volume_coeff: f64,
    live: DspLiveHandles,
    eq: ParametricEq,
    convolver: Option<PartitionedConvolver>,
    crossfeed: Bs2bCrossfeed,
    resampler: Option<VesperResampler>,
    dsd_modulator: Option<SigmaDeltaModulator>,
    dsd_scratch_bytes: Vec<u8>,
    dsd_scratch_dop: Vec<i32>,
    dither: TpdfDither,
    dsp_scratch: Vec<f64>,
    conv_scratch: Vec<f64>,
    resampled_scratch: Vec<f64>,
}

impl DspPipeline {
    /// Constructs a DSP pipeline with default standalone telemetry handles.
    pub fn new(
        source: &AudioFormat,
        req: &TrackRequest,
        config: &AudioConfig,
        target_rate: u32,
        wire_format: StreamFormatDescriptor,
        actual_output_mode: OutputMode,
    ) -> Result<Self, AudioError> {
        let live = DspLiveHandles::default();
        live.exclusive_volume_bits.store(
            config.exclusive_volume_linear.clamp(0.0, 1.0).to_bits(),
            Ordering::Relaxed,
        );
        Self::with_live_handles(
            source,
            req,
            config,
            target_rate,
            wire_format,
            actual_output_mode,
            live,
        )
    }

    /// Constructs a DSP pipeline wired to shared engine telemetry and live volume atomics.
    pub fn with_live_handles(
        source: &AudioFormat,
        req: &TrackRequest,
        config: &AudioConfig,
        target_rate: u32,
        wire_format: StreamFormatDescriptor,
        actual_output_mode: OutputMode,
        live: DspLiveHandles,
    ) -> Result<Self, AudioError> {
        let is_dsd_stream = source.is_dop || source.is_native_dsd;
        let in_channels = source.channels.max(1) as usize;
        let out_channels = wire_format.channels.max(1) as usize;
        let bypass_active = bypass::should_bypass_dsp(
            config,
            actual_output_mode,
            source.sample_rate,
            target_rate,
            source.channels,
            source.bit_depth,
            wire_format,
            is_dsd_stream,
        );
        let effects_enabled = !bypass_active && !config.dsp.hard_bypass;

        let headroom_db = config.dsp.headroom_db.clamp(-6.0, 0.0);
        let headroom_linear = if !effects_enabled || headroom_db.abs() < 1e-6 {
            1.0
        } else {
            10.0_f64.powf(headroom_db / 20.0)
        };

        let replay_gain_linear = if !effects_enabled {
            1.0
        } else {
            compute_replaygain_linear(config.dsp.replay_gain, req)
        };

        let sw_volume_enabled = !bypass_active
            && !is_dsd_stream
            && actual_output_mode != OutputMode::WasapiShared
            && config.volume_mode == VolumeMode::Software64BitDithered;

        let initial_vol = f32::from_bits(live.exclusive_volume_bits.load(Ordering::Relaxed))
            .clamp(0.0, 1.0) as f64;
        // One-pole ~8 ms smoothing time constant at output sample rate to prevent zipper noise.
        let out_rate = wire_format.sample_rate.max(1) as f64;
        let sw_volume_coeff = 1.0 - (-1.0 / (out_rate * 0.008)).exp();

        let eq = if effects_enabled {
            ParametricEq::new(&config.dsp.eq, source.sample_rate, out_channels)
        } else {
            let disabled = crate::audio::types::EqConfig {
                enabled: false,
                preamp_db: 0.0,
                bands: Vec::new(),
            };
            ParametricEq::new(&disabled, source.sample_rate, out_channels)
        };

        let convolver = if effects_enabled && out_channels == 2 {
            PartitionedConvolver::from_config(&config.dsp.convolution, source.sample_rate)?
        } else {
            None
        };

        let crossfeed = if !effects_enabled {
            Bs2bCrossfeed::new(source.sample_rate, Default::default())
        } else {
            Bs2bCrossfeed::new(source.sample_rate, config.dsp.crossfeed)
        };

        let dsd_modulator = if effects_enabled
            && (wire_format.is_native_dsd || wire_format.is_dop)
            && !is_dsd_stream
        {
            SigmaDeltaModulator::new(source.sample_rate, out_channels, config.dsp.pcm_to_dsd)
        } else {
            None
        };

        let resampler = if !bypass_active && dsd_modulator.is_none() && target_rate != source.sample_rate {
            Some(VesperResampler::new(
                source.sample_rate,
                target_rate,
                out_channels,
                config.dsp.filter_phase,
                config.dsp.filter_roll_off,
            )?)
        } else {
            None
        };

        Ok(Self {
            bypass_active,
            hard_bypass: config.dsp.hard_bypass,
            source_sample_rate: source.sample_rate,
            source_bit_depth: source.bit_depth,
            wire_format,
            sample_format: wire_format.to_sample_format(),
            in_channels,
            out_channels,
            headroom_linear,
            replay_gain_linear,
            sw_volume_enabled,
            sw_volume_current: if sw_volume_enabled { initial_vol } else { 1.0 },
            sw_volume_coeff,
            live,
            eq,
            convolver,
            crossfeed,
            resampler,
            dsd_modulator,
            dsd_scratch_bytes: Vec::new(),
            dsd_scratch_dop: Vec::new(),
            dither: TpdfDither::new(config.dsp.dither),
            dsp_scratch: Vec::new(),
            conv_scratch: Vec::new(),
            resampled_scratch: Vec::new(),
        })
    }

    /// True if hard Bit-Perfect bypass is active (samples untouched).
    pub const fn is_bypass_active(&self) -> bool {
        self.bypass_active
    }

    /// Negotiated output wire format.
    pub const fn wire_format(&self) -> StreamFormatDescriptor {
        self.wire_format
    }

    /// Current linear ReplayGain multiplier (`1.0` when bypassed or inactive).
    pub const fn replay_gain_linear(&self) -> f64 {
        self.replay_gain_linear
    }

    /// True sample rate of the mono `f32` samples emitted to the FFT tap ring buffer.
    ///
    /// Returns the wire PCM sample rate only when the PCM resampler actively transforms the
    /// stream; returns the source sample rate during bypass, DSD passthrough, or PCM -> DSD
    /// (where the FFT is tapped before the Sigma-Delta modulator).
    pub const fn fft_sample_rate(&self) -> u32 {
        if !self.bypass_active && self.dsd_modulator.is_none() && self.resampler.is_some() {
            self.wire_format.sample_rate
        } else {
            self.source_sample_rate
        }
    }

    /// Updates the source bit depth during a gapless same-rate transition (e.g. 16-bit ↔ 24-bit
    /// on an `I24In32` wire) so `pack_bit_exact` applies the exact shift for the incoming decoder.
    pub fn set_source_bit_depth(&mut self, bit_depth: u16) {
        self.source_bit_depth = bit_depth;
    }

    /// Updates the ReplayGain multiplier during a gapless same-format track transition.
    pub fn update_replay_gain(
        &mut self,
        mode: crate::audio::types::ReplayGainMode,
        req: &TrackRequest,
    ) {
        self.replay_gain_linear = if self.bypass_active || self.hard_bypass {
            1.0
        } else {
            compute_replaygain_linear(mode, req)
        };
    }

    /// Updates live DSP coefficients in place without stopping the audio stream or reloading IR WAVs.
    ///
    /// Caller must ensure hardware topology, resampler/modulator settings, IR path/enable state,
    /// `hard_bypass`, and bypass state remain unchanged.
    pub fn apply_live_config(&mut self, config: &AudioConfig, req: &TrackRequest) {
        if self.bypass_active || self.hard_bypass {
            return;
        }
        let headroom_db = config.dsp.headroom_db.clamp(-6.0, 0.0);
        self.headroom_linear = if headroom_db.abs() < 1e-6 {
            1.0
        } else {
            10.0_f64.powf(headroom_db / 20.0)
        };
        self.replay_gain_linear = compute_replaygain_linear(config.dsp.replay_gain, req);
        self.eq
            .update(&config.dsp.eq, self.source_sample_rate, self.out_channels);
        self.crossfeed
            .update(self.source_sample_rate, config.dsp.crossfeed);
        if let Some(conv) = &mut self.convolver {
            let gain = 10.0_f64.powf(config.dsp.convolution.gain_db.clamp(-12.0, 6.0) / 20.0);
            conv.set_gain_linear(gain);
        }
    }

    /// Resets stateful DSP processors (e.g., after seeking).
    pub fn reset(&mut self) {
        self.eq.reset();
        if let Some(c) = &mut self.convolver {
            c.reset();
        }
        self.crossfeed.reset();
        if let Some(r) = &mut self.resampler {
            r.reset();
        }
        if let Some(m) = &mut self.dsd_modulator {
            m.reset();
        }
    }

    /// Processes one decoded chunk into wire-ready bytes and appends a mono `f32` FFT tap.
    pub fn process(
        &mut self,
        pcm_f64: &[f64],
        pcm_i32: &[i32],
        out_wire_bytes: &mut Vec<u8>,
        out_fft_mono: &mut Vec<f32>,
    ) -> Result<usize, AudioError> {
        out_wire_bytes.clear();
        out_fft_mono.clear();

        if self.bypass_active {
            let frames = pcm_i32.len() / self.in_channels.max(1);
            pack_bit_exact(
                pcm_i32,
                self.source_bit_depth,
                self.sample_format,
                out_wire_bytes,
            );
            tap_mono_f32(pcm_f64, self.in_channels, out_fft_mono);
            return Ok(frames);
        }

        // Full double-precision DSP path: Channel Remix -> Headroom -> ReplayGain -> 10-band EQ -> Conv -> BS2B -> Resampler -> 64-bit Volume -> Clip Meter -> TPDF Dither.
        remix_channels_f64(pcm_f64, self.in_channels, self.out_channels, &mut self.dsp_scratch);

        let pre_gain = self.headroom_linear * self.replay_gain_linear;
        if (pre_gain - 1.0).abs() > 1e-9 {
            for s in &mut self.dsp_scratch {
                *s *= pre_gain;
            }
        }

        self.eq.process_in_place(&mut self.dsp_scratch);

        if let Some(conv) = &mut self.convolver {
            conv.process_interleaved(&self.dsp_scratch, &mut self.conv_scratch, self.out_channels);
            std::mem::swap(&mut self.dsp_scratch, &mut self.conv_scratch);
            if self.dsp_scratch.is_empty() {
                return Ok(0);
            }
        }

        self.crossfeed.process_in_place(&mut self.dsp_scratch, self.out_channels);

        let frames = if let Some(mut modulator) = self.dsd_modulator.take() {
            let mut scratch = std::mem::take(&mut self.dsp_scratch);
            self.apply_post_gain_and_meter(&mut scratch);
            tap_mono_f32(&scratch, self.out_channels, out_fft_mono);
            let out_frames = if self.wire_format.is_native_dsd {
                modulator.process_to_dsd_bytes(&scratch, &mut self.dsd_scratch_bytes);
                out_wire_bytes.extend_from_slice(&self.dsd_scratch_bytes);
                self.dsd_scratch_bytes.len() / self.out_channels.max(1)
            } else {
                modulator.process_to_dop_i32(&scratch, &mut self.dsd_scratch_dop);
                pack_bit_exact(&self.dsd_scratch_dop, 24, self.sample_format, out_wire_bytes);
                self.dsd_scratch_dop.len() / self.out_channels.max(1)
            };
            self.dsp_scratch = scratch;
            self.dsd_modulator = Some(modulator);
            out_frames
        } else if let Some(resampler) = &mut self.resampler {
            self.resampled_scratch.clear();
            let written =
                resampler.process_interleaved(&self.dsp_scratch, &mut self.resampled_scratch)?;
            let mut resampled = std::mem::take(&mut self.resampled_scratch);
            self.apply_post_gain_and_meter(&mut resampled);
            self.pack_dithered(&resampled, out_wire_bytes);
            tap_mono_f32(&resampled, self.out_channels, out_fft_mono);
            self.resampled_scratch = resampled;
            written
        } else {
            let written = self.dsp_scratch.len() / self.out_channels.max(1);
            let mut scratch = std::mem::take(&mut self.dsp_scratch);
            self.apply_post_gain_and_meter(&mut scratch);
            self.pack_dithered(&scratch, out_wire_bytes);
            tap_mono_f32(&scratch, self.out_channels, out_fft_mono);
            self.dsp_scratch = scratch;
            written
        };

        Ok(frames)
    }

    /// Flushes any buffered convolver, resampler, and modulator tail frames at track end.
    pub fn flush(
        &mut self,
        out_wire_bytes: &mut Vec<u8>,
        out_fft_mono: &mut Vec<f32>,
    ) -> Result<usize, AudioError> {
        out_wire_bytes.clear();
        out_fft_mono.clear();
        if self.bypass_active {
            return Ok(0);
        }

        let mut total_written = 0usize;

        // 1. Flush any residual overlap-save latency & IR tail from the convolver first.
        if let Some(conv) = &mut self.convolver {
            let mut tail = std::mem::take(&mut self.dsp_scratch);
            tail.clear();
            conv.flush(&mut tail, self.out_channels);
            if !tail.is_empty() {
                self.crossfeed.process_in_place(&mut tail, self.out_channels);
                if let Some(mut modulator) = self.dsd_modulator.take() {
                    self.apply_post_gain_and_meter(&mut tail);
                    tap_mono_f32(&tail, self.out_channels, out_fft_mono);
                    if self.wire_format.is_native_dsd {
                        modulator.process_to_dsd_bytes(&tail, &mut self.dsd_scratch_bytes);
                        out_wire_bytes.extend_from_slice(&self.dsd_scratch_bytes);
                        total_written += self.dsd_scratch_bytes.len() / self.out_channels.max(1);
                    } else {
                        modulator.process_to_dop_i32(&tail, &mut self.dsd_scratch_dop);
                        pack_bit_exact(&self.dsd_scratch_dop, 24, self.sample_format, out_wire_bytes);
                        total_written += self.dsd_scratch_dop.len() / self.out_channels.max(1);
                    }
                    self.dsd_modulator = Some(modulator);
                } else if let Some(resampler) = &mut self.resampler {
                    self.resampled_scratch.clear();
                    let written =
                        resampler.process_interleaved(&tail, &mut self.resampled_scratch)?;
                    if written > 0 {
                        let mut resampled = std::mem::take(&mut self.resampled_scratch);
                        self.apply_post_gain_and_meter(&mut resampled);
                        self.pack_dithered(&resampled, out_wire_bytes);
                        tap_mono_f32(&resampled, self.out_channels, out_fft_mono);
                        self.resampled_scratch = resampled;
                        total_written += written;
                    }
                } else {
                    self.apply_post_gain_and_meter(&mut tail);
                    self.pack_dithered(&tail, out_wire_bytes);
                    tap_mono_f32(&tail, self.out_channels, out_fft_mono);
                    total_written += tail.len() / self.out_channels.max(1);
                }
            }
            self.dsp_scratch = tail;
        }

        // 2. Flush any remaining frames inside the Sigma-Delta pre-upsampler or PCM resampler.
        if let Some(mut modulator) = self.dsd_modulator.take() {
            if self.wire_format.is_native_dsd {
                modulator.flush_to_dsd_bytes(&mut self.dsd_scratch_bytes);
                if !self.dsd_scratch_bytes.is_empty() {
                    out_wire_bytes.extend_from_slice(&self.dsd_scratch_bytes);
                    total_written += self.dsd_scratch_bytes.len() / self.out_channels.max(1);
                }
            } else {
                modulator.flush_to_dop_i32(&mut self.dsd_scratch_dop);
                if !self.dsd_scratch_dop.is_empty() {
                    pack_bit_exact(&self.dsd_scratch_dop, 24, self.sample_format, out_wire_bytes);
                    total_written += self.dsd_scratch_dop.len() / self.out_channels.max(1);
                }
            }
            self.dsd_modulator = Some(modulator);
        } else if let Some(resampler) = &mut self.resampler {
            self.resampled_scratch.clear();
            let written = resampler.flush(&mut self.resampled_scratch)?;
            if written > 0 {
                let mut resampled = std::mem::take(&mut self.resampled_scratch);
                self.apply_post_gain_and_meter(&mut resampled);
                self.pack_dithered(&resampled, out_wire_bytes);
                tap_mono_f32(&resampled, self.out_channels, out_fft_mono);
                self.resampled_scratch = resampled;
                total_written += written;
            }
        }

        Ok(total_written)
    }

    /// Applies de-zippered 64-bit float software volume and updates lock-free peak/clip meters.
    fn apply_post_gain_and_meter(&mut self, samples: &mut [f64]) {
        let ch = self.out_channels.max(1);
        if self.sw_volume_enabled {
            let target = f32::from_bits(self.live.exclusive_volume_bits.load(Ordering::Relaxed))
                .clamp(0.0, 1.0) as f64;
            let coeff = self.sw_volume_coeff;
            let mut cur = self.sw_volume_current;
            for frame in samples.chunks_exact_mut(ch) {
                cur += (target - cur) * coeff;
                if (target - cur).abs() < 1e-7 {
                    cur = target;
                }
                for s in frame {
                    *s *= cur;
                }
            }
            self.sw_volume_current = cur;
        }

        // Peak hold & clip detection (|sample| > 1.0 indicates inter-sample or DSP clipping).
        let mut max_abs = 0.0_f64;
        let mut clips = 0_u64;
        for &s in samples.iter() {
            let a = s.abs();
            if a > max_abs {
                max_abs = a;
            }
            if a > 1.0 {
                clips += 1;
            }
        }
        if clips > 0 {
            self.live.clip_count.fetch_add(clips, Ordering::Relaxed);
        }
        let chunk_dbfs = if max_abs > 1e-12 {
            (20.0 * max_abs.log10()) as f32
        } else {
            -120.0_f32
        };
        let mut prev_bits = self.live.peak_dbfs_bits.load(Ordering::Relaxed);
        loop {
            let prev = f32::from_bits(prev_bits);
            if chunk_dbfs <= prev {
                break;
            }
            match self.live.peak_dbfs_bits.compare_exchange_weak(
                prev_bits,
                chunk_dbfs.to_bits(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => prev_bits = actual,
            }
        }
    }

    fn pack_dithered(&mut self, samples: &[f64], out: &mut Vec<u8>) {
        let bps = self.sample_format.bytes_per_sample();
        out.reserve(samples.len() * bps);
        match self.sample_format {
            SampleFormat::DsdRawU8 => {
                // DSD raw bytes should always travel through `bypass_active`; safeguard silence if hit.
                out.resize(out.len() + samples.len(), 0x69);
            }
            SampleFormat::I16 => {
                for &s in samples {
                    let v = self.dither.quantize_i16(s);
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
            SampleFormat::I24Packed => {
                for &s in samples {
                    let v = self.dither.quantize_i24(s);
                    let bytes = v.to_le_bytes();
                    out.extend_from_slice(&bytes[0..3]);
                }
            }
            SampleFormat::I24In32 => {
                for &s in samples {
                    let v = self.dither.quantize_i24(s) << 8;
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
            SampleFormat::I32 => {
                for &s in samples {
                    let v = self.dither.quantize_i32(s);
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
            SampleFormat::F32 => {
                for &s in samples {
                    let v = s.clamp(-1.0, 1.0) as f32;
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
}

/// Packs exact integer source samples (or raw Native DSD bytes) with zero modification (Bit-Perfect).
fn pack_bit_exact(
    samples: &[i32],
    source_bits: u16,
    wire_fmt: SampleFormat,
    out: &mut Vec<u8>,
) {
    let bps = wire_fmt.bytes_per_sample();
    out.reserve(samples.len() * bps);

    match wire_fmt {
        SampleFormat::DsdRawU8 => {
            for &s in samples {
                out.push(s as u8);
            }
        }
        SampleFormat::I16 => {
            for &s in samples {
                let shifted = if source_bits < 16 {
                    s << (16 - source_bits)
                } else if source_bits > 16 {
                    s >> (source_bits - 16)
                } else {
                    s
                };
                let v = shifted.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        SampleFormat::I24Packed => {
            for &s in samples {
                let v = if source_bits > 24 {
                    s >> (source_bits - 24)
                } else {
                    s << (24 - source_bits)
                };
                let bytes = v.to_le_bytes();
                out.extend_from_slice(&bytes[0..3]);
            }
        }
        SampleFormat::I24In32 => {
            for &s in samples {
                let v = if source_bits > 24 {
                    (s >> (source_bits - 24)) << 8
                } else {
                    s << (32 - source_bits)
                };
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        SampleFormat::I32 => {
            for &s in samples {
                let v = if source_bits > 32 {
                    s >> (source_bits - 32)
                } else {
                    s << (32 - source_bits)
                };
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        SampleFormat::F32 => {
            let scale = 1.0_f32 / (1u64 << source_bits.saturating_sub(1)) as f32;
            for &s in samples {
                let v = (s as f32 * scale).clamp(-1.0, 1.0);
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
}

fn tap_mono_f32(interleaved: &[f64], channels: usize, out_mono: &mut Vec<f32>) {
    let ch = channels.max(1);
    let inv_ch = 1.0 / ch as f64;
    out_mono.reserve(interleaved.len() / ch);
    for frame in interleaved.chunks_exact(ch) {
        let mut sum = 0.0f64;
        for &s in frame {
            sum += s;
        }
        out_mono.push((sum * inv_ch) as f32);
    }
}

/// Remixes interleaved `f64` PCM from `in_ch` to `out_ch` cleanly so mono, stereo,
/// and multichannel files match the active WASAPI/ASIO wire channel count.
pub fn remix_channels_f64(input: &[f64], in_ch: usize, out_ch: usize, out: &mut Vec<f64>) {
    out.clear();
    let src_ch = in_ch.max(1);
    let dst_ch = out_ch.max(1);
    if src_ch == dst_ch {
        out.extend_from_slice(input);
        return;
    }

    let frames = input.len() / src_ch;
    out.reserve(frames * dst_ch);

    if src_ch == 1 && dst_ch >= 2 {
        for &m in input {
            out.push(m);
            out.push(m);
            for _ in 2..dst_ch {
                out.push(0.0);
            }
        }
    } else if src_ch == 2 && dst_ch > 2 {
        for frame in input.as_chunks::<2>().0 {
            out.push(frame[0]);
            out.push(frame[1]);
            for _ in 2..dst_ch {
                out.push(0.0);
            }
        }
    } else if src_ch > 2 && dst_ch == 2 {
        if src_ch <= 6 {
            for frame in input.chunks_exact(src_ch) {
                let [l, r] =
                    crate::audio::decoder::sacd::downmix::downmix_frame_to_stereo(frame);
                out.push(l);
                out.push(r);
            }
        } else {
            // Peak-safe symmetric folddown for 7/8-channel layouts (FL, FR, FC, LFE, BL, BR, SL, SR).
            const C: f64 = std::f64::consts::FRAC_1_SQRT_2;
            const NORM: f64 = 1.0 / (1.0 + 3.0 * C);
            for frame in input.chunks_exact(src_ch) {
                let fl = frame[0];
                let fr = frame[1];
                let fc = frame.get(2).copied().unwrap_or(0.0);
                let bl = frame.get(4).copied().unwrap_or(0.0);
                let br = frame.get(5).copied().unwrap_or(0.0);
                let sl = frame.get(6).copied().unwrap_or(0.0);
                let sr = frame.get(7).copied().unwrap_or(0.0);
                out.push(((fl + C * (fc + bl + sl)) * NORM).clamp(-1.0, 1.0));
                out.push(((fr + C * (fc + br + sr)) * NORM).clamp(-1.0, 1.0));
            }
        }
    } else if dst_ch == 1 {
        let inv = 1.0 / src_ch as f64;
        for frame in input.chunks_exact(src_ch) {
            let sum: f64 = frame.iter().copied().sum();
            out.push(sum * inv);
        }
    } else {
        for frame in input.chunks_exact(src_ch) {
            for c in 0..dst_ch {
                out.push(frame.get(c).copied().unwrap_or(0.0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::types::{CodecKind, DitherMode, PcmToDsdRate, UpsamplingMode};
    use std::f64::consts::PI;

    fn make_pcm_fmt(sample_rate: u32, bit_depth: u16, channels: u16) -> AudioFormat {
        AudioFormat {
            codec: CodecKind::Flac,
            sample_rate,
            bit_depth,
            channels,
            total_frames: Some(sample_rate as u64),
            bitrate_kbps: None,
            is_dop: false,
            is_native_dsd: false,
            dsd_rate: None,
        }
    }

    #[test]
    fn bypass_guard_disables_bypass_on_truncation_or_float_and_keeps_bit_exact_cases() {
        let mut cfg = AudioConfig::default();
        cfg.dsp.hard_bypass = true;
        cfg.dsp.dither = DitherMode::Tpdf;
        let req = TrackRequest::from_path("test.flac");

        // 24-bit source -> 16-bit wire MUST disable bypass and produce clean dithered sine.
        let fmt24 = make_pcm_fmt(48_000, 24, 2);
        let wire16 = StreamFormatDescriptor {
            sample_rate: 48_000,
            channels: 2,
            bits_per_sample: 16,
            valid_bits_per_sample: 16,
            is_float: false,
            is_dop: false,
            is_native_dsd: false,
        };
        assert!(!bypass::should_bypass_dsp(
            &cfg,
            OutputMode::WasapiExclusive,
            48_000,
            48_000,
            2,
            24,
            wire16,
            false
        ));
        let mut dsp24_to_16 =
            DspPipeline::new(&fmt24, &req, &cfg, 48_000, wire16, OutputMode::WasapiExclusive)
                .expect("dsp");
        assert!(!dsp24_to_16.is_bypass_active());

        let frames = 2048usize;
        let mut pcm_f64 = Vec::with_capacity(frames * 2);
        let mut pcm_i32 = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = 0.75 * (2.0 * PI * 1000.0 * i as f64 / 48_000.0).sin();
            pcm_f64.push(s);
            pcm_f64.push(s);
            let q = (s * 8_388_607.0).round() as i32;
            pcm_i32.push(q);
            pcm_i32.push(q);
        }
        let mut wire_bytes = Vec::new();
        let mut fft = Vec::new();
        dsp24_to_16
            .process(&pcm_f64, &pcm_i32, &mut wire_bytes, &mut fft)
            .expect("process");
        let max_err = wire_bytes
            .as_chunks::<2>()
            .0
            .iter()
            .zip(pcm_f64.iter())
            .map(|(b, &orig)| {
                let sample = i16::from_le_bytes([b[0], b[1]]) as f64 / 32_768.0;
                (sample - orig).abs()
            })
            .fold(0.0_f64, f64::max);
        assert!(
            max_err < 1e-3,
            "24->16 dithered sine clipped or distorted: max_err={max_err}"
        );

        // 32-bit -> 24-bit packed and 24-bit -> f32 MUST disable bypass.
        let wire24p = StreamFormatDescriptor {
            sample_rate: 48_000,
            channels: 2,
            bits_per_sample: 24,
            valid_bits_per_sample: 24,
            is_float: false,
            is_dop: false,
            is_native_dsd: false,
        };
        let wire_f32 = StreamFormatDescriptor {
            sample_rate: 48_000,
            channels: 2,
            bits_per_sample: 32,
            valid_bits_per_sample: 32,
            is_float: true,
            is_dop: false,
            is_native_dsd: false,
        };
        assert!(!bypass::should_bypass_dsp(
            &cfg,
            OutputMode::WasapiExclusive,
            48_000,
            48_000,
            2,
            32,
            wire24p,
            false
        ));
        assert!(!bypass::should_bypass_dsp(
            &cfg,
            OutputMode::WasapiExclusive,
            48_000,
            48_000,
            2,
            24,
            wire_f32,
            false
        ));

        // Defensive pack_bit_exact right-shift checks (24->16 and 32->24 packed).
        let mut packed = Vec::new();
        let s24 = 0x40_00_00_i32; // +0.5 full scale in 24-bit
        pack_bit_exact(&[s24], 24, SampleFormat::I16, &mut packed);
        let out16 = i16::from_le_bytes([packed[0], packed[1]]);
        assert_eq!(out16, 0x4000);

        packed.clear();
        let s32 = 0x40_00_00_00_i32; // +0.5 full scale in 32-bit
        pack_bit_exact(&[s32], 32, SampleFormat::I24Packed, &mut packed);
        let out24 = i32::from_le_bytes([packed[0], packed[1], packed[2], 0]);
        assert_eq!(out24, 0x40_00_00);

        // Bit-exact cases remain bypassed.
        let wire24_in_32 = StreamFormatDescriptor {
            sample_rate: 48_000,
            channels: 2,
            bits_per_sample: 32,
            valid_bits_per_sample: 24,
            is_float: false,
            is_dop: false,
            is_native_dsd: false,
        };
        let wire32 = StreamFormatDescriptor {
            sample_rate: 48_000,
            channels: 2,
            bits_per_sample: 32,
            valid_bits_per_sample: 32,
            is_float: false,
            is_dop: false,
            is_native_dsd: false,
        };
        assert!(bypass::should_bypass_dsp(
            &cfg,
            OutputMode::WasapiExclusive,
            48_000,
            48_000,
            2,
            16,
            wire16,
            false
        ));
        assert!(bypass::should_bypass_dsp(
            &cfg,
            OutputMode::WasapiExclusive,
            48_000,
            48_000,
            2,
            16,
            wire24_in_32,
            false
        ));
        assert!(bypass::should_bypass_dsp(
            &cfg,
            OutputMode::WasapiExclusive,
            48_000,
            48_000,
            2,
            24,
            wire24p,
            false
        ));
        assert!(bypass::should_bypass_dsp(
            &cfg,
            OutputMode::WasapiExclusive,
            48_000,
            48_000,
            2,
            24,
            wire24_in_32,
            false
        ));
        assert!(bypass::should_bypass_dsp(
            &cfg,
            OutputMode::WasapiExclusive,
            48_000,
            48_000,
            2,
            24,
            wire32,
            false
        ));

        // Verify exact sample preservation on 24-bit -> I24Packed bypass.
        let mut dsp_bp =
            DspPipeline::new(&fmt24, &req, &cfg, 48_000, wire24p, OutputMode::WasapiExclusive)
                .expect("dsp bp");
        assert!(dsp_bp.is_bypass_active());
        let src_samples = [0x12_34_56_i32, -0x23_45_67_i32];
        let src_f64 = [0.0, 0.0];
        dsp_bp
            .process(&src_f64, &src_samples, &mut wire_bytes, &mut fft)
            .expect("process bp");
        let rec0 = (wire_bytes[0] as i32)
            | ((wire_bytes[1] as i32) << 8)
            | ((wire_bytes[2] as i8 as i32) << 16);
        let rec1 = (wire_bytes[3] as i32)
            | ((wire_bytes[4] as i32) << 8)
            | ((wire_bytes[5] as i8 as i32) << 16);
        assert_eq!([rec0, rec1], src_samples);
    }

    #[test]
    fn fft_sample_rate_reflects_actual_tap_rate() {
        let fmt44 = make_pcm_fmt(44_100, 24, 2);
        let req = TrackRequest::from_path("test.flac");

        // Bypass -> source sample rate.
        let mut cfg = AudioConfig::default();
        cfg.dsp.hard_bypass = true;
        let wire44 = StreamFormatDescriptor {
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 32,
            valid_bits_per_sample: 24,
            is_float: false,
            is_dop: false,
            is_native_dsd: false,
        };
        let dsp_bp =
            DspPipeline::new(&fmt44, &req, &cfg, 44_100, wire44, OutputMode::WasapiExclusive)
                .unwrap();
        assert_eq!(dsp_bp.fft_sample_rate(), 44_100);

        // Resampler active -> wire sample rate.
        cfg.dsp.hard_bypass = false;
        cfg.dsp.upsampling = UpsamplingMode::Integer4x;
        let wire176 = StreamFormatDescriptor {
            sample_rate: 176_400,
            ..wire44
        };
        let dsp_rs =
            DspPipeline::new(&fmt44, &req, &cfg, 176_400, wire176, OutputMode::WasapiExclusive)
                .unwrap();
        assert_eq!(dsp_rs.fft_sample_rate(), 176_400);

        // PCM -> DSD DoP active -> source sample rate (tapped before Sigma-Delta modulator).
        cfg.dsp.upsampling = UpsamplingMode::Off;
        cfg.dsp.pcm_to_dsd.rate = PcmToDsdRate::Dsd64;
        let wire_dop = StreamFormatDescriptor {
            sample_rate: 176_400,
            is_dop: true,
            ..wire44
        };
        let dsp_dop =
            DspPipeline::new(&fmt44, &req, &cfg, 176_400, wire_dop, OutputMode::WasapiExclusive)
                .unwrap();
        assert_eq!(dsp_dop.fft_sample_rate(), 44_100);
    }

    #[test]
    fn gapless_16bit_to_24bit_on_i24in32_wire_is_bit_exact() {
        let fmt16 = AudioFormat {
            codec: CodecKind::Flac,
            sample_rate: 44_100,
            bit_depth: 16,
            channels: 2,
            total_frames: None,
            bitrate_kbps: None,
            is_dop: false,
            is_native_dsd: false,
            dsd_rate: None,
        };
        let wire_i24_in_32 = StreamFormatDescriptor {
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 32,
            valid_bits_per_sample: 24,
            is_float: false,
            is_dop: false,
            is_native_dsd: false,
        };
        let mut cfg = AudioConfig::default();
        cfg.dsp.hard_bypass = true;
        let req = TrackRequest::from_path("a.flac");
        let mut dsp = DspPipeline::new(
            &fmt16,
            &req,
            &cfg,
            44_100,
            wire_i24_in_32,
            OutputMode::WasapiExclusive,
        )
        .unwrap();
        assert!(dsp.is_bypass_active());

        let mut wire_out = Vec::new();
        let mut fft_out = Vec::new();
        // 16-bit sample 0x1234 -> shifted left 16 bits into 32-bit container => 0x1234_0000
        dsp.process(&[0.0, 0.0], &[0x1234, -0x1234], &mut wire_out, &mut fft_out)
            .unwrap();
        assert_eq!(i32::from_le_bytes(wire_out[0..4].try_into().unwrap()), 0x1234_0000);

        // Swap gaplessly to 24-bit source: sample 0x123456 -> shifted left 8 bits => 0x1234_5600
        dsp.set_source_bit_depth(24);
        dsp.process(&[0.0, 0.0], &[0x123456, -0x123456], &mut wire_out, &mut fft_out)
            .unwrap();
        assert_eq!(i32::from_le_bytes(wire_out[0..4].try_into().unwrap()), 0x1234_5600);
    }
}
