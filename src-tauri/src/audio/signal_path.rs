//! Real-time Signal Path Inspector model and builder.

use serde::{Deserialize, Serialize};

use crate::audio::types::{
    AudioConfig, AudioFormat, CodecKind, CrossfeedPreset, DitherMode, FilterPhase, FilterRollOff,
    OutputMode, PcmToDsdRate, ReplayGainMode, StreamFormatDescriptor, UpsamplingMode, VolumeMode,
};

/// Overall audio integrity classification shown in the Player Bar & Inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SignalQuality {
    /// Unaltered source samples delivered directly to hardware via WASAPI Exclusive or ASIO.
    BitPerfect,
    /// Deliberate audiophile processing (upsampling, EQ, Headroom, ReplayGain, 64-bit Volume, or DSD-to-PCM).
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
    /// Optional clarifying badge detail (e.g., `"64-bit Volume"` when attenuating < 0 dB).
    #[serde(default)]
    pub classification_detail: Option<String>,
    /// True when the active track is preloaded in RAM (Memory Play).
    #[serde(default)]
    pub ram_cached: bool,
    /// True when the software/hardware volume slider can attenuate the active stream safely.
    #[serde(default = "default_true")]
    pub volume_controllable: bool,
    pub output_mode: OutputMode,
    pub device_name: String,
    pub nodes: Vec<SignalNode>,
}

const fn default_true() -> bool {
    true
}

impl SignalPath {
    /// Builds a signal path description without RAM cache metadata (back-compatible helper).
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
        Self::build_with_memory(
            source,
            config,
            target_rate,
            wire,
            device_name,
            actual_output_mode,
            bit_perfect_bypass,
            None,
        )
    }

    /// Builds an accurate signal path description including Memory Play status and Volume Mode.
    #[allow(clippy::too_many_arguments)]
    pub fn build_with_memory(
        source: &AudioFormat,
        config: &AudioConfig,
        target_rate: u32,
        wire: StreamFormatDescriptor,
        device_name: &str,
        actual_output_mode: OutputMode,
        bit_perfect_bypass: bool,
        ram_cached_bytes: Option<usize>,
    ) -> Self {
        let mut nodes = Vec::with_capacity(11);

        // 1. Source
        let src_detail = if let Some(dsd_rate) = source.dsd_rate {
            format!(
                "{} ({:.2} MHz) · {} ch",
                format_dsd_multiplier(dsd_rate),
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

        // 1b. Optional Memory Play node
        let ram_cached = ram_cached_bytes.is_some();
        if let Some(bytes) = ram_cached_bytes {
            nodes.push(SignalNode {
                stage: "Memory".to_owned(),
                label: "RAM Cached".to_owned(),
                detail: format!("{:.1} MB preloaded · zero disk I/O jitter", bytes as f64 / (1024.0 * 1024.0)),
                status: NodeStatus::BitPerfect,
            });
        }

        // 2. Decoder
        let decoder_name = match source.codec {
            CodecKind::WavPack => "WavPack",
            CodecKind::SacdIso => "SACD ISO",
            _ => "Symphonia",
        };
        let (dec_label, dec_detail, dec_status) = if source.is_native_dsd {
            let reader_label = match source.codec {
                CodecKind::SacdIso => "SACD ISO Native DSD Reader",
                CodecKind::WavPack => "WavPack Native DSD Reader",
                _ => "Native DSD Reader",
            };
            (
                reader_label.to_owned(),
                format!(
                    "{} raw 1-bit stream (no DoP framing)",
                    format_dsd_multiplier(source.dsd_rate.unwrap_or(0))
                ),
                NodeStatus::BitPerfect,
            )
        } else if source.is_dop {
            let packer_label = match source.codec {
                CodecKind::SacdIso => "SACD ISO DoP v1.1 Packer",
                CodecKind::WavPack => "WavPack DoP v1.1 Packer",
                _ => "DoP v1.1 Packer",
            };
            (
                packer_label.to_owned(),
                format!("0x05/0xFA markers · 24-bit / {}", format_khz(source.sample_rate)),
                NodeStatus::BitPerfect,
            )
        } else if source.dsd_rate.is_some() {
            let dec_prefix = match source.codec {
                CodecKind::SacdIso => "SACD ISO · ",
                CodecKind::WavPack => "WavPack · ",
                _ => "",
            };
            (
                format!("{dec_prefix}Multi-Stage DSD Decimator"),
                format!(
                    "3-stage Byte-LUT/HB/Kaiser · {} kHz LPF · {:+.0} dB -> {}",
                    config.dsp.dsd_pcm.lowpass_hz / 1000,
                    config.dsp.dsd_pcm.gain_db,
                    format_khz(source.sample_rate)
                ),
                NodeStatus::Enhanced,
            )
        } else if bit_perfect_bypass {
            (
                decoder_name.to_owned(),
                format!("Bit-exact {}-bit integer PCM", source.bit_depth),
                NodeStatus::BitPerfect,
            )
        } else {
            (
                decoder_name.to_owned(),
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

        let mut any_dsp_active = source.dsd_rate.is_some() && !source.is_dop && !source.is_native_dsd;
        let mut classification_detail: Option<String> = None;

        // 3. Optional Headroom (ISP guard)
        if !bit_perfect_bypass && !config.dsp.hard_bypass && config.dsp.headroom_db < -1e-6 {
            any_dsp_active = true;
            nodes.push(SignalNode {
                stage: "Headroom".to_owned(),
                label: "Digital Headroom".to_owned(),
                detail: format!("{:.1} dB ISP Guard", config.dsp.headroom_db),
                status: NodeStatus::Enhanced,
            });
        }

        // 4. Optional ReplayGain
        if !bit_perfect_bypass
            && !config.dsp.hard_bypass
            && config.dsp.replay_gain != ReplayGainMode::Off
        {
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

        // 5. Optional Parametric EQ
        if !bit_perfect_bypass && !config.dsp.hard_bypass && config.dsp.eq.enabled {
            let active_bands = config
                .dsp
                .eq
                .bands
                .iter()
                .filter(|b| b.enabled && b.gain_db.abs() > 1e-6)
                .count();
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

        // 5b. Optional Partitioned FFT Convolution
        if !bit_perfect_bypass
            && !config.dsp.hard_bypass
            && config.dsp.convolution.enabled
            && config.dsp.convolution.ir_path.is_some()
        {
            any_dsp_active = true;
            let ch_label = match config.dsp.convolution.ir_channels {
                4 => "True-Stereo 4ch",
                2 => "Stereo",
                _ => "Mono",
            };
            nodes.push(SignalNode {
                stage: "Convolution".to_owned(),
                label: format!("Partitioned FFT ({ch_label})"),
                detail: format!(
                    "Overlap-Save f64 · {} taps · {:+.1} dB",
                    config.dsp.convolution.ir_frames, config.dsp.convolution.gain_db
                ),
                status: NodeStatus::Enhanced,
            });
        }

        // 5c. Optional BS2B Headphone Crossfeed
        if !bit_perfect_bypass
            && !config.dsp.hard_bypass
            && config.dsp.crossfeed.preset != CrossfeedPreset::Off
        {
            any_dsp_active = true;
            if let Some((fcut, feed)) = config.dsp.crossfeed.effective_params() {
                nodes.push(SignalNode {
                    stage: "Crossfeed".to_owned(),
                    label: "BS2B Headphone Crossfeed".to_owned(),
                    detail: format!("{fcut} Hz · {feed:.1} dB ({:?})", config.dsp.crossfeed.preset),
                    status: NodeStatus::Enhanced,
                });
            }
        }

        let pcm_to_dsd_active = !bit_perfect_bypass
            && !config.dsp.hard_bypass
            && config.dsp.pcm_to_dsd.rate != PcmToDsdRate::Off
            && (wire.is_native_dsd || wire.is_dop)
            && !source.is_native_dsd
            && !source.is_dop;

        // 5d. Optional PCM → DSD Sigma-Delta Modulator
        if pcm_to_dsd_active {
            any_dsp_active = true;
            let transport = if wire.is_native_dsd {
                "Native DSD"
            } else {
                "DoP v1.1"
            };
            nodes.push(SignalNode {
                stage: "Modulator".to_owned(),
                label: "PCM -> DSD Sigma-Delta".to_owned(),
                detail: format!(
                    "{:?} · {:?} · {transport}",
                    config.dsp.pcm_to_dsd.rate, config.dsp.pcm_to_dsd.order
                ),
                status: NodeStatus::Enhanced,
            });
        }

        // 6. Resampler (skipped when PCM→DSD modulator handles sinc pre-upsampling)
        if !bit_perfect_bypass && !pcm_to_dsd_active && target_rate != source.sample_rate {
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
            let resampler_label = match config.dsp.filter_phase {
                FilterPhase::LinearPhase => "Rubato FFT Sinc",
                FilterPhase::MinimumPhase => "Polyphase Minimum-Phase",
            };
            nodes.push(SignalNode {
                stage: "Resampler".to_owned(),
                label: resampler_label.to_owned(),
                detail: format!("{mode_str} · {phase_str} · {rolloff_str} · {}", format_khz(target_rate)),
                status: NodeStatus::Enhanced,
            });
        }

        // 7. Volume control (Exclusive / ASIO modes)
        let is_dsd = source.is_dop || source.is_native_dsd;
        let sw_vol_attenuating = !is_dsd
            && actual_output_mode != OutputMode::WasapiShared
            && config.volume_mode == VolumeMode::Software64BitDithered
            && config.exclusive_volume_linear < 0.9999;
        if actual_output_mode != OutputMode::WasapiShared {
            match config.volume_mode {
                VolumeMode::HardwareEndpoint => {
                    classification_detail = Some("DAC Hardware Vol".to_owned());
                    let db = linear_to_db_str(config.exclusive_volume_linear);
                    nodes.push(SignalNode {
                        stage: "Volume".to_owned(),
                        label: "Hardware Endpoint Volume".to_owned(),
                        detail: format!(
                            "{db} · UAC2 / DAC endpoint volume (bit-exactness depends on DAC volume circuit)"
                        ),
                        status: NodeStatus::BitPerfect,
                    });
                }
                VolumeMode::Software64BitDithered if sw_vol_attenuating => {
                    any_dsp_active = true;
                    classification_detail = Some("64-bit Volume".to_owned());
                    let db = linear_to_db_str(config.exclusive_volume_linear);
                    nodes.push(SignalNode {
                        stage: "Volume".to_owned(),
                        label: "64-bit Float Volume".to_owned(),
                        detail: format!("{db} · de-zippered f64 + TPDF dither"),
                        status: NodeStatus::Enhanced,
                    });
                }
                _ => {}
            }
        }

        // 8. Dither / Quantization
        if !bit_perfect_bypass
            && !wire.is_float
            && !wire.is_native_dsd
            && !wire.is_dop
            && config.dsp.dither == DitherMode::Tpdf
        {
            any_dsp_active = true;
            nodes.push(SignalNode {
                stage: "Dither".to_owned(),
                label: "TPDF Dither".to_owned(),
                detail: format!("Quantized to {}-bit integer", wire.valid_bits_per_sample),
                status: NodeStatus::Enhanced,
            });
        }

        // 9. Output
        let (out_label, out_status) = match actual_output_mode {
            OutputMode::WasapiExclusive if wire.is_dop => {
                ("WASAPI Exclusive (DoP)", NodeStatus::BitPerfect)
            }
            OutputMode::WasapiExclusive => ("WASAPI Exclusive", NodeStatus::BitPerfect),
            OutputMode::Asio if wire.is_native_dsd => ("ASIO Native DSD", NodeStatus::BitPerfect),
            OutputMode::Asio => ("ASIO PCM", NodeStatus::BitPerfect),
            OutputMode::WasapiShared => ("WASAPI Shared", NodeStatus::Shared),
        };
        let wire_fmt_str = if wire.is_native_dsd {
            format!(
                "{} Direct",
                format_dsd_multiplier(source.dsd_rate.unwrap_or(wire.sample_rate * 8))
            )
        } else if wire.is_float {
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
            detail: match actual_output_mode {
                OutputMode::Asio => format!("Direct Driver · {wire_fmt_str}"),
                _ => format!("Event-Driven · {} · {} ms", wire_fmt_str, config.buffer_ms),
            },
            status: out_status,
        });

        // 10. Device
        nodes.push(SignalNode {
            stage: "Device".to_owned(),
            label: device_name.to_owned(),
            detail: match actual_output_mode {
                OutputMode::WasapiExclusive | OutputMode::Asio => "Hardware clock active".to_owned(),
                OutputMode::WasapiShared => "Windows system mixer".to_owned(),
            },
            status: out_status,
        });

        let rate_preserved = source.sample_rate == wire.sample_rate;
        let depth_preserved = wire.is_native_dsd || wire.is_float || wire.valid_bits_per_sample >= source.bit_depth;
        let classification = if actual_output_mode == OutputMode::WasapiShared {
            SignalQuality::Shared
        } else if bit_perfect_bypass && rate_preserved && depth_preserved && !any_dsp_active {
            SignalQuality::BitPerfect
        } else {
            SignalQuality::Enhanced
        };

        let is_dsd_wire =
            source.is_dop || source.is_native_dsd || wire.is_dop || wire.is_native_dsd;
        let volume_controllable = match actual_output_mode {
            OutputMode::WasapiShared => true,
            OutputMode::WasapiExclusive | OutputMode::Asio => match config.volume_mode {
                VolumeMode::FixedFullScale => false,
                VolumeMode::HardwareEndpoint => true,
                VolumeMode::Software64BitDithered => !is_dsd_wire,
            },
        };

        Self {
            classification,
            classification_detail,
            ram_cached,
            volume_controllable,
            output_mode: actual_output_mode,
            device_name: device_name.to_owned(),
            nodes,
        }
    }
}

fn linear_to_db_str(linear: f32) -> String {
    let clamped = linear.clamp(0.0, 1.0);
    if clamped <= 0.0001 {
        "-∞ dB".to_owned()
    } else if clamped >= 0.9999 {
        "0.0 dB".to_owned()
    } else {
        format!("{:.1} dB", 20.0 * clamped.log10())
    }
}

fn format_dsd_multiplier(dsd_rate: u32) -> String {
    if dsd_rate == 0 {
        return "DSD".to_owned();
    }
    if dsd_rate.is_multiple_of(48_000) && !dsd_rate.is_multiple_of(44_100) {
        format!("DSD{} (48k)", dsd_rate / 48_000)
    } else if dsd_rate.is_multiple_of(44_100) {
        format!("DSD{}", dsd_rate / 44_100)
    } else if dsd_rate.is_multiple_of(48_000) {
        format!("DSD{} (48k)", dsd_rate / 48_000)
    } else {
        format!("DSD{}", (dsd_rate as f64 / 44_100.0).round() as u32)
    }
}

fn format_khz(rate_hz: u32) -> String {
    if rate_hz.is_multiple_of(1000) {
        format!("{} kHz", rate_hz / 1000)
    } else {
        format!("{:.1} kHz", rate_hz as f64 / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsd_48k_multiplier_and_decoder_names_are_accurate() {
        assert_eq!(format_dsd_multiplier(3_072_000), "DSD64 (48k)");
        assert_eq!(format_dsd_multiplier(6_144_000), "DSD128 (48k)");
        assert_eq!(format_dsd_multiplier(2_822_400), "DSD64");
        assert_eq!(format_dsd_multiplier(5_644_800), "DSD128");

        let dsd48_src = AudioFormat {
            codec: CodecKind::SacdIso,
            sample_rate: 192_000,
            bit_depth: 1,
            channels: 2,
            total_frames: None,
            bitrate_kbps: None,
            is_dop: true,
            is_native_dsd: false,
            dsd_rate: Some(3_072_000),
        };
        let wire_dop = StreamFormatDescriptor {
            sample_rate: 192_000,
            channels: 2,
            bits_per_sample: 24,
            valid_bits_per_sample: 24,
            is_float: false,
            is_dop: true,
            is_native_dsd: false,
        };
        let sp = SignalPath::build_with_memory(
            &dsd48_src,
            &AudioConfig::default(),
            192_000,
            wire_dop,
            "DAC",
            OutputMode::WasapiExclusive,
            true,
            None,
        );
        assert!(sp.nodes[0].detail.contains("DSD64 (48k)"), "got {}", sp.nodes[0].detail);
        assert!(!sp.nodes[0].detail.contains("DSD69"));
        assert!(sp.nodes[1].label.contains("SACD ISO"));

        let wv_src = AudioFormat {
            codec: CodecKind::WavPack,
            sample_rate: 44_100,
            bit_depth: 24,
            channels: 2,
            total_frames: None,
            bitrate_kbps: None,
            is_dop: false,
            is_native_dsd: false,
            dsd_rate: None,
        };
        let wire_pcm = StreamFormatDescriptor {
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 32,
            valid_bits_per_sample: 24,
            is_float: false,
            is_dop: false,
            is_native_dsd: false,
        };
        let sp_wv = SignalPath::build_with_memory(
            &wv_src,
            &AudioConfig::default(),
            44_100,
            wire_pcm,
            "DAC",
            OutputMode::WasapiExclusive,
            true,
            None,
        );
        assert_eq!(sp_wv.nodes[1].label, "WavPack");
    }

    #[test]
    fn volume_controllable_reflects_actual_dsd_and_pcm_wire_state() {
        let base_cfg = AudioConfig {
            volume_mode: VolumeMode::Software64BitDithered,
            ..AudioConfig::default()
        };
        let dsd_dop_src = AudioFormat {
            codec: CodecKind::Dsf,
            sample_rate: 176_400,
            bit_depth: 1,
            channels: 2,
            total_frames: None,
            bitrate_kbps: None,
            is_dop: true,
            is_native_dsd: false,
            dsd_rate: Some(2_822_400),
        };
        let wire_dop = StreamFormatDescriptor {
            sample_rate: 176_400,
            channels: 2,
            bits_per_sample: 24,
            valid_bits_per_sample: 24,
            is_float: false,
            is_dop: true,
            is_native_dsd: false,
        };
        let sp_dop = SignalPath::build_with_memory(
            &dsd_dop_src,
            &base_cfg,
            176_400,
            wire_dop,
            "DAC",
            OutputMode::WasapiExclusive,
            true,
            None,
        );
        assert!(!sp_dop.volume_controllable);

        // DSD-to-PCM with Software 64-bit volume IS controllable.
        let dsd_pcm_src = AudioFormat {
            is_dop: false,
            is_native_dsd: false,
            ..dsd_dop_src.clone()
        };
        let wire_pcm = StreamFormatDescriptor {
            is_dop: false,
            is_native_dsd: false,
            ..wire_dop
        };
        let sp_pcm = SignalPath::build_with_memory(
            &dsd_pcm_src,
            &base_cfg,
            176_400,
            wire_pcm,
            "DAC",
            OutputMode::WasapiExclusive,
            false,
            None,
        );
        assert!(sp_pcm.volume_controllable);

        // PCM-to-DSD DoP locks software volume.
        let pcm_src = AudioFormat {
            codec: CodecKind::Flac,
            sample_rate: 44_100,
            bit_depth: 24,
            channels: 2,
            total_frames: None,
            bitrate_kbps: None,
            is_dop: false,
            is_native_dsd: false,
            dsd_rate: None,
        };
        let sp_mod = SignalPath::build_with_memory(
            &pcm_src,
            &base_cfg,
            176_400,
            wire_dop,
            "DAC",
            OutputMode::WasapiExclusive,
            false,
            None,
        );
        assert!(!sp_mod.volume_controllable);

        // HardwareEndpoint on DSD remains controllable; FixedFullScale always locks.
        let hw_cfg = AudioConfig {
            volume_mode: VolumeMode::HardwareEndpoint,
            ..AudioConfig::default()
        };
        assert!(
            SignalPath::build_with_memory(
                &dsd_dop_src,
                &hw_cfg,
                176_400,
                wire_dop,
                "DAC",
                OutputMode::WasapiExclusive,
                true,
                None,
            )
            .volume_controllable
        );
        let fixed_cfg = AudioConfig {
            volume_mode: VolumeMode::FixedFullScale,
            ..AudioConfig::default()
        };
        assert!(
            !SignalPath::build_with_memory(
                &pcm_src,
                &fixed_cfg,
                44_100,
                wire_pcm,
                "DAC",
                OutputMode::WasapiExclusive,
                true,
                None,
            )
            .volume_controllable
        );
    }
}
