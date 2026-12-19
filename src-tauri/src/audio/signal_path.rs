//! Real-time Signal Path Inspector model and builder.

use serde::{Deserialize, Serialize};

use crate::audio::types::{
    AudioConfig, AudioFormat, DitherMode, FilterPhase, FilterRollOff, OutputMode, ReplayGainMode,
    StreamFormatDescriptor, UpsamplingMode,
};

/// Overall audio integrity classification shown in the Player Bar & Inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SignalQuality {
    /// Unaltered source samples delivered directly to hardware via WASAPI Exclusive.
    BitPerfect,
    /// Deliberate audiophile processing (upsampling, EQ, ReplayGain, DSD-to-PCM, or dither).
    Enhanced,
    /// Routed through the Windows shared-mode audio mixer.
    Shared,
}

/// Per-node visual indicator status inside the Signal Path chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeStatus {
    BitPerfect,
    Enhanced,
    Shared,
    Bypassed,
}

/// Single processing stage inside the Signal Path chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalNode {
    pub stage: String,
    pub label: String,
    pub detail: String,
    pub status: NodeStatus,
}

/// Complete real-time signal path description.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalPath {
    pub classification: SignalQuality,
    pub output_mode: OutputMode,
    pub device_name: String,
    pub nodes: Vec<SignalNode>,
}

impl SignalPath {
    /// Builds an accurate signal path description from actual negotiated parameters.
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        source: &AudioFormat,
        config: &AudioConfig,
        target_rate: u32,
        wire: StreamFormatDescriptor,
        device_name: &str,
        actual_output_mode: OutputMode,
        bit_perfect_bypass: bool,
    ) -> Self {
        let mut nodes = Vec::with_capacity(8);

        // 1. Source
        let src_detail = if let Some(dsd_rate) = source.dsd_rate {
            format!(
                "DSD{} ({:.2} MHz) · {} ch",
                dsd_rate / 44_100,
                dsd_rate as f64 / 1_000_000.0,
                source.channels
            )
        } else {
            let rate_str = format_khz(source.sample_rate);
            match source.bitrate_kbps {
                Some(kbps) => format!(
                    "{}-bit / {} · {} ch · {} kbps",
                    source.bit_depth, rate_str, source.channels, kbps
                ),
                None => format!(
                    "{}-bit / {} · {} ch",
                    source.bit_depth, rate_str, source.channels
                ),
            }
        };
        nodes.push(SignalNode {
            stage: "Source".to_owned(),
            label: format!(
                "{} {}",
                source.codec.badge_label(),
                if source.codec.is_lossless() {
                    "Lossless"
                } else {
                    "Compressed"
                }
            ),
            detail: src_detail,
            status: if source.codec.is_lossless() {
                NodeStatus::BitPerfect
            } else {
                NodeStatus::Enhanced
            },
        });

        // 2. Decoder
        let (dec_label, dec_detail, dec_status) = if source.is_dop {
            (
                "DoP v1.1 Packer".to_owned(),
                format!("0x05/0xFA markers · 24-bit / {}", format_khz(source.sample_rate)),
                NodeStatus::BitPerfect,
            )
        } else if source.dsd_rate.is_some() {
            (
                "DSD-to-PCM Decimator".to_owned(),
                format!("64-tap FIR · f64 -> {}", format_khz(source.sample_rate)),
                NodeStatus::Enhanced,
            )
        } else if bit_perfect_bypass {
            (
                "Symphonia".to_owned(),
                format!("Bit-exact {}-bit integer PCM", source.bit_depth),
                NodeStatus::BitPerfect,
            )
        } else {
            (
                "Symphonia".to_owned(),
                "PCM 64-bit Float (DSP internal)".to_owned(),
                NodeStatus::Enhanced,
            )
        };
        nodes.push(SignalNode {
            stage: "Decoder".to_owned(),
            label: dec_label,
            detail: dec_detail,
            status: dec_status,
        });

        let mut any_dsp_active = source.dsd_rate.is_some() && !source.is_dop;

        // 3. Optional ReplayGain
        if !bit_perfect_bypass && config.dsp.replay_gain != ReplayGainMode::Off {
            any_dsp_active = true;
            let mode_label = match config.dsp.replay_gain {
                ReplayGainMode::Track => "Track Gain",
                ReplayGainMode::Album => "Album Gain",
                ReplayGainMode::Off => unreachable!(),
            };
            nodes.push(SignalNode {
                stage: "ReplayGain".to_owned(),
                label: mode_label.to_owned(),
                detail: "Peak-safe f64 attenuation".to_owned(),
                status: NodeStatus::Enhanced,
            });
        }

        // 4. Optional Parametric EQ
        if !bit_perfect_bypass && config.dsp.eq.enabled {
            let active_bands = config.dsp.eq.bands.iter().filter(|b| b.enabled && b.gain_db.abs() > 1e-6).count();
            if active_bands > 0 || config.dsp.eq.preamp_db.abs() > 1e-6 {
                any_dsp_active = true;
                nodes.push(SignalNode {
                    stage: "Parametric EQ".to_owned(),
                    label: "10-Band Biquad (f64)".to_owned(),
                    detail: format!(
                        "{active_bands} active bands · Preamp {:+.1} dB",
                        config.dsp.eq.preamp_db
                    ),
                    status: NodeStatus::Enhanced,
                });
            }
        }

        // 5. Resampler
        if !bit_perfect_bypass && target_rate != source.sample_rate {
            any_dsp_active = true;
            let mode_str = match config.dsp.upsampling {
                UpsamplingMode::Off => "Rate Match",
                UpsamplingMode::Integer2x => "2x Integer",
                UpsamplingMode::Integer4x => "4x Integer",
                UpsamplingMode::FixedRate(_) => "Fixed Target",
            };
            let phase_str = match config.dsp.filter_phase {
                FilterPhase::LinearPhase => "Linear Phase",
                FilterPhase::MinimumPhase => "Minimum Phase",
            };
            let rolloff_str = match config.dsp.filter_roll_off {
                FilterRollOff::Steep => "Steep",
                FilterRollOff::Gentle => "Gentle",
            };
            nodes.push(SignalNode {
                stage: "Resampler".to_owned(),
                label: "Rubato Windowed Sinc".to_owned(),
                detail: format!("{mode_str} · {phase_str} · {rolloff_str} · {}", format_khz(target_rate)),
                status: NodeStatus::Enhanced,
            });
        }

        // 6. Dither / Quantization
        if !bit_perfect_bypass && !wire.is_float && config.dsp.dither == DitherMode::Tpdf {
            any_dsp_active = true;
            nodes.push(SignalNode {
                stage: "Dither".to_owned(),
                label: "TPDF Dither".to_owned(),
                detail: format!("Quantized to {}-bit integer", wire.valid_bits_per_sample),
                status: NodeStatus::Enhanced,
            });
        }

        // 7. Output
        let (out_label, out_status) = match actual_output_mode {
            OutputMode::WasapiExclusive => ("WASAPI Exclusive", NodeStatus::BitPerfect),
            OutputMode::WasapiShared => ("WASAPI Shared", NodeStatus::Shared),
        };
        let wire_fmt_str = if wire.is_float {
            format!("32-bit float / {}", format_khz(wire.sample_rate))
        } else if wire.bits_per_sample != wire.valid_bits_per_sample {
            format!(
                "{}-in-{} / {}",
                wire.valid_bits_per_sample,
                wire.bits_per_sample,
                format_khz(wire.sample_rate)
            )
        } else {
            format!(
                "{}-bit / {}",
                wire.valid_bits_per_sample,
                format_khz(wire.sample_rate)
            )
        };
        nodes.push(SignalNode {
            stage: "Output".to_owned(),
            label: out_label.to_owned(),
            detail: format!("Event-Driven · {} · {} ms", wire_fmt_str, config.buffer_ms),
            status: out_status,
        });

        // 8. Device
        nodes.push(SignalNode {
            stage: "Device".to_owned(),
            label: device_name.to_owned(),
            detail: match actual_output_mode {
                OutputMode::WasapiExclusive => "Hardware clock active".to_owned(),
                OutputMode::WasapiShared => "Windows system mixer".to_owned(),
            },
            status: out_status,
        });

        let rate_preserved = source.sample_rate == wire.sample_rate;
        let depth_preserved = wire.is_float || wire.valid_bits_per_sample >= source.bit_depth;
        let classification = if actual_output_mode == OutputMode::WasapiShared {
            SignalQuality::Shared
        } else if bit_perfect_bypass && rate_preserved && depth_preserved && !any_dsp_active {
            SignalQuality::BitPerfect
        } else {
            SignalQuality::Enhanced
        };

        Self {
            classification,
            output_mode: actual_output_mode,
            device_name: device_name.to_owned(),
            nodes,
        }
    }
}

fn format_khz(rate_hz: u32) -> String {
    if rate_hz.is_multiple_of(1000) {
        format!("{} kHz", rate_hz / 1000)
    } else {
        format!("{:.1} kHz", rate_hz as f64 / 1000.0)
    }
}
