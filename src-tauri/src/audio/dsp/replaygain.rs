//! ReplayGain calculation with peak-limiting protection.

use crate::audio::types::{ReplayGainMode, TrackRequest};

/// Computes a safe linear gain multiplier from ReplayGain tags.
pub fn compute_replaygain_linear(mode: ReplayGainMode, req: &TrackRequest) -> f64 {
    let gain_db = match mode {
        ReplayGainMode::Off => return 1.0,
        ReplayGainMode::Track => req.replay_gain_track_db.or(req.replay_gain_album_db),
        ReplayGainMode::Album => req.replay_gain_album_db.or(req.replay_gain_track_db),
    };

    let Some(db) = gain_db else {
        return 1.0;
    };

    let mut linear = 10.0_f64.powf(db / 20.0);

    // Prevent digital clipping if tag peak * gain exceeds 0 dBFS.
    if let Some(peak) = req.replay_gain_peak
        && peak > 0.0
        && linear * peak > 1.0
    {
        linear = 1.0 / peak;
    }

    linear.clamp(0.0, 4.0)
}
