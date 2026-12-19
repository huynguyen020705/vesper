//! Complete DSP pipeline combining ReplayGain, 10-band EQ, Rubato resampling,
//! TPDF dithering, and hard Bit-Perfect integer packing.

pub mod bypass;
pub mod dither;
pub mod eq;
pub mod replaygain;
pub mod resampler;

use crate::audio::dsp::dither::TpdfDither;
use crate::audio::dsp::eq::ParametricEq;
use crate::audio::dsp::replaygain::compute_replaygain_linear;
use crate::audio::dsp::resampler::VesperResampler;
use crate::audio::types::{
    AudioConfig, AudioError, AudioFormat, OutputMode, SampleFormat, StreamFormatDescriptor,
    TrackRequest,
};

/// Orchestrates audio processing between decoder output and wire-format bytes.
pub struct DspPipeline {
    bypass_active: bool,
    source_bit_depth: u16,
    wire_format: StreamFormatDescriptor,
    sample_format: SampleFormat,
    channels: usize,
    replay_gain_linear: f64,
    eq: ParametricEq,
    resampler: Option<VesperResampler>,
    dither: TpdfDither,
    dsp_scratch: Vec<f64>,
    resampled_scratch: Vec<f64>,
}

impl DspPipeline {
    /// Constructs a new DSP pipeline for the given source, config, and negotiated wire format.
    pub fn new(
        source: &AudioFormat,
        req: &TrackRequest,
        config: &AudioConfig,
        target_rate: u32,
        wire_format: StreamFormatDescriptor,
        actual_output_mode: OutputMode,
    ) -> Result<Self, AudioError> {
        let bypass_active = bypass::should_bypass_dsp(
            config,
            actual_output_mode,
            source.sample_rate,
            target_rate,
            source.is_dop,
        );

        let channels = source.channels as usize;
        let replay_gain_linear = if bypass_active {
            1.0
        } else {
            compute_replaygain_linear(config.dsp.replay_gain, req)
        };

        let eq = ParametricEq::new(&config.dsp.eq, source.sample_rate, channels);

        let resampler = if !bypass_active && target_rate != source.sample_rate {
            Some(VesperResampler::new(
                source.sample_rate,
                target_rate,
                channels,
                config.dsp.filter_phase,
                config.dsp.filter_roll_off,
            )?)
        } else {
            None
        };

        Ok(Self {
            bypass_active,
            source_bit_depth: source.bit_depth,
            wire_format,
            sample_format: wire_format.to_sample_format(),
            channels,
            replay_gain_linear,
            eq,
            resampler,
            dither: TpdfDither::new(config.dsp.dither),
            dsp_scratch: Vec::new(),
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

    /// Resets stateful DSP processors (e.g., after seeking).
    pub fn reset(&mut self) {
        self.eq.reset();
        if let Some(r) = &mut self.resampler {
            r.reset();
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
            let frames = pcm_i32.len() / self.channels.max(1);
            pack_bit_exact(
                pcm_i32,
                self.source_bit_depth,
                self.sample_format,
                out_wire_bytes,
            );
            tap_mono_f32(pcm_f64, self.channels, out_fft_mono);
            return Ok(frames);
        }

        // Full double-precision DSP path: ReplayGain -> 10-band EQ -> Rubato Sinc -> TPDF Dither.
        self.dsp_scratch.clear();
        self.dsp_scratch.extend_from_slice(pcm_f64);

        if (self.replay_gain_linear - 1.0).abs() > 1e-9 {
            let g = self.replay_gain_linear;
            for s in &mut self.dsp_scratch {
                *s *= g;
            }
        }

        self.eq.process_in_place(&mut self.dsp_scratch);

        let frames = if let Some(resampler) = &mut self.resampler {
            self.resampled_scratch.clear();
            let written = resampler.process_interleaved(&self.dsp_scratch, &mut self.resampled_scratch)?;
            let resampled = std::mem::take(&mut self.resampled_scratch);
            self.pack_dithered(&resampled, out_wire_bytes);
            tap_mono_f32(&resampled, self.channels, out_fft_mono);
            self.resampled_scratch = resampled;
            written
        } else {
            let written = self.dsp_scratch.len() / self.channels.max(1);
            let scratch = std::mem::take(&mut self.dsp_scratch);
            self.pack_dithered(&scratch, out_wire_bytes);
            tap_mono_f32(&scratch, self.channels, out_fft_mono);
            self.dsp_scratch = scratch;
            written
        };

        Ok(frames)
    }

    /// Flushes any buffered resampler tail frames at track end.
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
        if let Some(resampler) = &mut self.resampler {
            self.resampled_scratch.clear();
            let written = resampler.flush(&mut self.resampled_scratch)?;
            if written > 0 {
                let resampled = std::mem::take(&mut self.resampled_scratch);
                self.pack_dithered(&resampled, out_wire_bytes);
                tap_mono_f32(&resampled, self.channels, out_fft_mono);
                self.resampled_scratch = resampled;
            }
            return Ok(written);
        }
        Ok(0)
    }

    fn pack_dithered(&mut self, samples: &[f64], out: &mut Vec<u8>) {
        let bps = self.sample_format.bytes_per_sample();
        out.reserve(samples.len() * bps);
        match self.sample_format {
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

/// Packs exact integer source samples into wire bytes with zero modification (Bit-Perfect).
fn pack_bit_exact(
    samples: &[i32],
    source_bits: u16,
    wire_fmt: SampleFormat,
    out: &mut Vec<u8>,
) {
    let bps = wire_fmt.bytes_per_sample();
    out.reserve(samples.len() * bps);

    match wire_fmt {
        SampleFormat::I16 => {
            for &s in samples {
                let v = if source_bits < 16 {
                    (s << (16 - source_bits)) as i16
                } else {
                    s.clamp(i16::MIN as i32, i16::MAX as i32) as i16
                };
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        SampleFormat::I24Packed => {
            let shift = 24u16.saturating_sub(source_bits);
            for &s in samples {
                let v = s << shift;
                let bytes = v.to_le_bytes();
                out.extend_from_slice(&bytes[0..3]);
            }
        }
        SampleFormat::I24In32 => {
            let shift = 32u16.saturating_sub(source_bits);
            for &s in samples {
                let v = s << shift;
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        SampleFormat::I32 => {
            let shift = 32u16.saturating_sub(source_bits);
            for &s in samples {
                let v = s << shift;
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
