//! 10-band Parametric EQ using Direct Form II Transposed `f64` biquad filters
//! and AutoEQ `.txt` profile import/export.

use std::f64::consts::PI;

use crate::audio::types::{AudioError, EqBand, EqConfig, EqFilterType};

#[derive(Debug, Clone, Copy)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl BiquadCoeffs {
    const fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    /// Computes RBJ cookbook biquad coefficients in double precision (`f64`).
    fn from_band(band: &EqBand, sample_rate: f64) -> Self {
        if !band.enabled || band.gain_db.abs() < 1e-6 || sample_rate <= 0.0 {
            return Self::identity();
        }
        let nyquist = sample_rate * 0.49;
        let fc = band.freq_hz.clamp(10.0, nyquist);
        let q = band.q.clamp(0.1, 30.0);
        let a = 10.0_f64.powf(band.gain_db / 40.0);
        let w0 = 2.0 * PI * fc / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);

        let (b0, b1, b2, a0, a1, a2) = match band.filter_type {
            EqFilterType::Peaking => (
                1.0 + alpha * a,
                -2.0 * cos_w0,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cos_w0,
                1.0 - alpha / a,
            ),
            EqFilterType::LowShelf => {
                let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
                    (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
            EqFilterType::HighShelf => {
                let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0),
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos_w0),
                    (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
        };

        let inv_a0 = 1.0 / a0;
        Self {
            b0: b0 * inv_a0,
            b1: b1 * inv_a0,
            b2: b2 * inv_a0,
            a1: a1 * inv_a0,
            a2: a2 * inv_a0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct BiquadState {
    z1: f64,
    z2: f64,
}

/// Real-time 10-band stereo/multi-channel parametric equalizer.
pub struct ParametricEq {
    channels: usize,
    sample_rate: f64,
    preamp_linear: f64,
    enabled: bool,
    coeffs: Vec<BiquadCoeffs>,
    /// Layout: `[band * channels + ch]`
    states: Vec<BiquadState>,
}

impl ParametricEq {
    /// Creates a new EQ processor configured for `sample_rate` and `channels`.
    pub fn new(config: &EqConfig, sample_rate: u32, channels: usize) -> Self {
        let mut eq = Self {
            channels: channels.max(1),
            sample_rate: sample_rate as f64,
            preamp_linear: 1.0,
            enabled: false,
            coeffs: Vec::new(),
            states: Vec::new(),
        };
        eq.update(config, sample_rate, channels);
        eq
    }

    /// Recomputes filter coefficients while preserving states when topology is unchanged.
    pub fn update(&mut self, config: &EqConfig, sample_rate: u32, channels: usize) {
        let ch = channels.max(1);
        let topology_changed = self.channels != ch || self.coeffs.len() != config.bands.len();
        self.channels = ch;
        self.sample_rate = sample_rate as f64;
        self.enabled = config.enabled;
        self.preamp_linear = 10.0_f64.powf(config.preamp_db / 20.0);

        self.coeffs.clear();
        self.coeffs.reserve(config.bands.len());
        for band in &config.bands {
            self.coeffs.push(BiquadCoeffs::from_band(band, self.sample_rate));
        }

        if topology_changed {
            self.states.clear();
            self.states.resize(config.bands.len() * ch, BiquadState::default());
        }
    }

    /// Clears internal filter delay states (e.g. after seeking or track switch).
    pub fn reset(&mut self) {
        for s in &mut self.states {
            *s = BiquadState::default();
        }
    }

    /// Processes interleaved `f64` frames in-place with zero heap allocations.
    pub fn process_in_place(&mut self, interleaved: &mut [f64]) {
        if !self.enabled {
            return;
        }
        let ch = self.channels;
        let num_bands = self.coeffs.len();
        let preamp = self.preamp_linear;

        for frame in interleaved.chunks_exact_mut(ch) {
            for (c, sample) in frame.iter_mut().enumerate() {
                let mut x = *sample * preamp;
                for b in 0..num_bands {
                    let k = &self.coeffs[b];
                    let st = &mut self.states[b * ch + c];
                    let y = k.b0 * x + st.z1;
                    st.z1 = k.b1 * x - k.a1 * y + st.z2;
                    st.z2 = k.b2 * x - k.a2 * y;
                    x = y;
                }
                *sample = x;
            }
        }
    }
}

/// Parses an AutoEQ / EqualizerAPO `.txt` profile into an [`EqConfig`].
///
/// Supports lines such as:
/// - `Preamp: -6.2 dB`
/// - `Filter 1: ON PK Fc 105 Hz Gain 3.4 dB Q 0.70`
/// - `Filter 2: OFF LSC Fc 105 Hz Gain -2.0 dB Q 0.71`
pub fn parse_autoeq_txt(content: &str) -> Result<EqConfig, AudioError> {
    let mut preamp_db = 0.0f64;
    let mut bands = Vec::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("preamp:") {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if let Some(val_str) = tokens.get(1) {
                preamp_db = val_str
                    .parse::<f64>()
                    .map_err(|_| AudioError::Dsp(format!("invalid AutoEQ preamp: {val_str}")))?;
            }
        } else if lower.starts_with("filter ") {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            // Expected layout: Filter N: ON|OFF PK|LSC|HSC Fc <freq> Hz Gain <gain> dB [Q <q>]
            if tokens.len() < 10 {
                continue;
            }
            let enabled = tokens[2].eq_ignore_ascii_case("ON");
            let filter_type = match tokens[3].to_ascii_uppercase().as_str() {
                "PK" | "PEQ" => EqFilterType::Peaking,
                "LSC" | "LS" | "LSQ" => EqFilterType::LowShelf,
                "HSC" | "HS" | "HSQ" => EqFilterType::HighShelf,
                other => {
                    return Err(AudioError::Dsp(format!(
                        "unsupported AutoEQ filter type: {other}"
                    )));
                }
            };

            let freq_hz = find_value_after(&tokens, "fc")
                .ok_or_else(|| AudioError::Dsp(format!("missing Fc in AutoEQ line: {line}")))?;
            let gain_db = find_value_after(&tokens, "gain")
                .ok_or_else(|| AudioError::Dsp(format!("missing Gain in AutoEQ line: {line}")))?;
            let q = find_value_after(&tokens, "q").unwrap_or(0.707);

            bands.push(EqBand {
                enabled,
                filter_type,
                freq_hz,
                gain_db,
                q,
            });
        }
    }

    if bands.is_empty() {
        return Err(AudioError::Dsp(
            "no valid Filter entries found in AutoEQ profile".to_owned(),
        ));
    }

    Ok(EqConfig {
        enabled: true,
        preamp_db,
        bands,
    })
}

/// Serializes an [`EqConfig`] to standard AutoEQ / EqualizerAPO `.txt` format.
pub fn export_autoeq_txt(config: &EqConfig) -> String {
    let mut out = format!("Preamp: {:.2} dB\n", config.preamp_db);
    for (i, b) in config.bands.iter().enumerate() {
        let state = if b.enabled { "ON" } else { "OFF" };
        let ftype = match b.filter_type {
            EqFilterType::Peaking => "PK",
            EqFilterType::LowShelf => "LSC",
            EqFilterType::HighShelf => "HSC",
        };
        out.push_str(&format!(
            "Filter {}: {} {} Fc {:.1} Hz Gain {:.2} dB Q {:.3}\n",
            i + 1,
            state,
            ftype,
            b.freq_hz,
            b.gain_db,
            b.q
        ));
    }
    out
}

fn find_value_after(tokens: &[&str], key: &str) -> Option<f64> {
    for pair in tokens.windows(2) {
        if pair[0].eq_ignore_ascii_case(key) {
            return pair[1].parse::<f64>().ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_wave(sr: u32, frames: usize, freq_hz: f64, amp: f64, ch: usize) -> Vec<f64> {
        let mut out = Vec::with_capacity(frames * ch);
        for i in 0..frames {
            let v = amp * (2.0 * PI * freq_hz * i as f64 / sr as f64).sin();
            for _ in 0..ch {
                out.push(v);
            }
        }
        out
    }

    fn rms(samples: &[f64]) -> f64 {
        let sum: f64 = samples.iter().map(|s| s * s).sum();
        (sum / samples.len().max(1) as f64).sqrt()
    }

    fn measure_gain_db(cfg: &EqConfig, sr: u32, freq_hz: f64) -> f64 {
        let mut eq = ParametricEq::new(cfg, sr, 1);
        let mut sig = sine_wave(sr, 8192, freq_hz, 0.25, 1);
        let in_rms = rms(&sig[4096..]);
        eq.process_in_place(&mut sig);
        let out_rms = rms(&sig[4096..]);
        20.0 * (out_rms / in_rms).log10()
    }

    #[test]
    fn identity_and_disabled_eq_preserve_samples() {
        let input = sine_wave(48_000, 512, 1000.0, 0.4, 2);
        let disabled_cfg = EqConfig {
            enabled: false,
            preamp_db: -6.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::Peaking,
                freq_hz: 1000.0,
                gain_db: 9.0,
                q: 1.0,
            }],
        };
        let mut eq_off = ParametricEq::new(&disabled_cfg, 48_000, 2);
        let mut buf_off = input.clone();
        eq_off.process_in_place(&mut buf_off);
        assert_eq!(buf_off, input);

        let zero_cfg = EqConfig {
            enabled: true,
            preamp_db: 0.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::Peaking,
                freq_hz: 1000.0,
                gain_db: 0.0,
                q: 1.0,
            }],
        };
        let mut eq_zero = ParametricEq::new(&zero_cfg, 48_000, 2);
        let mut buf_zero = input.clone();
        eq_zero.process_in_place(&mut buf_zero);
        let max_err = input
            .iter()
            .zip(buf_zero.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f64, f64::max);
        assert!(max_err < 1e-15, "0 dB EQ should be identity, max_err={max_err}");
    }

    #[test]
    fn peaking_low_shelf_high_shelf_and_preamp() {
        let peak_boost = EqConfig {
            enabled: true,
            preamp_db: 0.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::Peaking,
                freq_hz: 1000.0,
                gain_db: 6.0,
                q: 1.41,
            }],
        };
        let db_boost = measure_gain_db(&peak_boost, 48_000, 1000.0);
        assert!((db_boost - 6.0).abs() < 0.2, "peak +6 dB got {db_boost:+.2} dB");

        let peak_cut = EqConfig {
            enabled: true,
            preamp_db: -3.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::Peaking,
                freq_hz: 1000.0,
                gain_db: -6.0,
                q: 1.41,
            }],
        };
        let db_cut = measure_gain_db(&peak_cut, 48_000, 1000.0);
        assert!((db_cut - (-9.0)).abs() < 0.25, "cut -6 + preamp -3 got {db_cut:+.2} dB");

        let low_shelf = EqConfig {
            enabled: true,
            preamp_db: 0.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::LowShelf,
                freq_hz: 200.0,
                gain_db: 6.0,
                q: 0.707,
            }],
        };
        assert!((measure_gain_db(&low_shelf, 48_000, 40.0) - 6.0).abs() < 0.4);
        assert!(measure_gain_db(&low_shelf, 48_000, 8000.0).abs() < 0.2);

        let high_shelf = EqConfig {
            enabled: true,
            preamp_db: 0.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::HighShelf,
                freq_hz: 4000.0,
                gain_db: -6.0,
                q: 0.707,
            }],
        };
        assert!((measure_gain_db(&high_shelf, 48_000, 16_000.0) - (-6.0)).abs() < 0.5);
        assert!(measure_gain_db(&high_shelf, 48_000, 100.0).abs() < 0.2);
    }

    #[test]
    fn reset_clears_delay_state() {
        let cfg = EqConfig {
            enabled: true,
            preamp_db: 0.0,
            bands: vec![EqBand {
                enabled: true,
                filter_type: EqFilterType::Peaking,
                freq_hz: 500.0,
                gain_db: 8.0,
                q: 3.0,
            }],
        };
        let mut eq = ParametricEq::new(&cfg, 48_000, 2);
        let mut warm = sine_wave(48_000, 256, 500.0, 0.3, 2);
        eq.process_in_place(&mut warm);
        eq.reset();

        let mut eq_fresh = ParametricEq::new(&cfg, 48_000, 2);
        let mut a = sine_wave(48_000, 256, 1200.0, 0.2, 2);
        let mut b = a.clone();
        eq.process_in_place(&mut a);
        eq_fresh.process_in_place(&mut b);
        assert_eq!(a, b, "reset must match freshly constructed filter state");
    }

    #[test]
    fn autoeq_parse_export_roundtrip_and_invalid_inputs() {
        let profile = "\
# Comment line
Preamp: -5.2 dB
Filter 1: ON LSC Fc 105 Hz Gain 3.5 dB Q 0.70
Filter 2: ON PK Fc 1000 Hz Gain -2.25 dB Q 1.41
Filter 3: OFF HSC Fc 9500 Hz Gain 4.0 dB Q 0.71
";
        let parsed = parse_autoeq_txt(profile).expect("valid AutoEQ profile");
        assert_eq!(parsed.bands.len(), 3);
        assert!((parsed.preamp_db - (-5.2)).abs() < 1e-6);
        assert!(parsed.bands[0].enabled);
        assert_eq!(parsed.bands[0].filter_type, EqFilterType::LowShelf);
        assert!(!parsed.bands[2].enabled);
        assert_eq!(parsed.bands[2].filter_type, EqFilterType::HighShelf);

        let exported = export_autoeq_txt(&parsed);
        let reparsed = parse_autoeq_txt(&exported).expect("re-parse exported AutoEQ");
        assert_eq!(reparsed.bands.len(), 3);
        assert!((reparsed.preamp_db - parsed.preamp_db).abs() < 1e-2);
        assert!((reparsed.bands[1].gain_db - (-2.25)).abs() < 1e-2);

        assert!(parse_autoeq_txt("# empty\nPreamp: -2.0 dB\n").is_err());
        assert!(parse_autoeq_txt("Preamp: bad dB\nFilter 1: ON PK Fc 100 Hz Gain 1 dB Q 1\n").is_err());
        assert!(parse_autoeq_txt("Filter 1: ON XYZ Fc 100 Hz Gain 1 dB Q 1\n").is_err());

        // LS/HS filters without explicit Q must parse cleanly with default Q = 0.707.
        let no_q = "\
Preamp: -3.5 dB
Filter 1: ON LS Fc 105 Hz Gain 3.5 dB
Filter 2: ON HS Fc 8000 Hz Gain -2.0 dB
";
        let parsed_no_q = parse_autoeq_txt(no_q).expect("LS/HS without Q should parse");
        assert_eq!(parsed_no_q.bands.len(), 2);
        assert_eq!(parsed_no_q.bands[0].filter_type, EqFilterType::LowShelf);
        assert_eq!(parsed_no_q.bands[1].filter_type, EqFilterType::HighShelf);
        assert!((parsed_no_q.bands[0].q - 0.707).abs() < 1e-6);
        assert!((parsed_no_q.bands[1].q - 0.707).abs() < 1e-6);
    }
}
