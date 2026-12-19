//! Hard Bit-Perfect bypass evaluation.

use crate::audio::types::{AudioConfig, OutputMode, ReplayGainMode, UpsamplingMode};

/// Returns `true` when the DSP pipeline MUST be bypassed to guarantee bit-exact output.
pub fn should_bypass_dsp(
    config: &AudioConfig,
    actual_output_mode: OutputMode,
    source_sample_rate: u32,
    target_sample_rate: u32,
    is_dop: bool,
) -> bool {
    // DoP v1.1 carries embedded 1-bit DSD markers in the MSB byte; modifying samples breaks DSD lock.
    if is_dop {
        return true;
    }

    if actual_output_mode != OutputMode::WasapiExclusive {
        return false;
    }

    if source_sample_rate != target_sample_rate {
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

    config.dsp.upsampling == UpsamplingMode::Off
        && config.dsp.replay_gain == ReplayGainMode::Off
        && eq_idle
}
