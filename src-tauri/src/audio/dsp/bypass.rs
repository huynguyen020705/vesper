//! Hard Bit-Perfect bypass evaluation.

use crate::audio::types::{
    AudioConfig, CrossfeedPreset, OutputMode, PcmToDsdRate, ReplayGainMode, StreamFormatDescriptor,
    UpsamplingMode, VolumeMode,
};

/// Returns `true` when the DSP pipeline MUST be bypassed to guarantee bit-exact output.
#[allow(clippy::too_many_arguments)]
pub fn should_bypass_dsp(
    config: &AudioConfig,
    actual_output_mode: OutputMode,
    source_sample_rate: u32,
    target_sample_rate: u32,
    source_channels: u16,
    source_bit_depth: u16,
    wire: StreamFormatDescriptor,
    is_dsd_stream: bool,
) -> bool {
    // DoP v1.1 and raw Native DSD streams cannot undergo PCM math without destroying the bitstream.
    if is_dsd_stream {
        return true;
    }

    if actual_output_mode == OutputMode::WasapiShared {
        return false;
    }

    // Float wire formats or bit-depth truncation (e.g. 24-bit -> 16-bit) must go through the
    // DSP + TPDF dither path rather than raw integer packing.
    if wire.is_float || source_bit_depth > wire.valid_bits_per_sample {
        return false;
    }

    if source_channels != wire.channels {
        return false;
    }

    if source_sample_rate != target_sample_rate {
        return false;
    }

    let sw_vol_attenuating = config.volume_mode == VolumeMode::Software64BitDithered
        && config.exclusive_volume_linear < 0.9999;

    if sw_vol_attenuating {
        return false;
    }

    if config.dsp.hard_bypass {
        return true;
    }

    let eq_idle = !config.dsp.eq.enabled
        || (config.dsp.eq.preamp_db.abs() < 1e-6
            && config
                .dsp
                .eq
                .bands
                .iter()
                .all(|b| !b.enabled || b.gain_db.abs() < 1e-6));

    let headroom_idle = config.dsp.headroom_db.abs() < 1e-6;
    let conv_idle = !config.dsp.convolution.enabled || config.dsp.convolution.ir_path.is_none();
    let crossfeed_idle = config.dsp.crossfeed.preset == CrossfeedPreset::Off;
    let pcm_to_dsd_idle = config.dsp.pcm_to_dsd.rate == PcmToDsdRate::Off;

    config.dsp.upsampling == UpsamplingMode::Off
        && config.dsp.replay_gain == ReplayGainMode::Off
        && headroom_idle
        && conv_idle
        && crossfeed_idle
        && pcm_to_dsd_idle
        && eq_idle
}
