//! Heavy precision & throughput verification suite for `VesperResampler`.
//!
//! Marked `#[ignore]` so default debug `cargo test` remains fast; executed in full during
//! release verification and GitHub Actions CI via:
//! `cargo test --release --test resampler_precision_tests -- --ignored --nocapture`

use std::f64::consts::PI;
use std::time::Instant;

use rustfft::num_complex::Complex;
use rustfft::FftPlanner;
use vesper_lib::audio::dsp::resampler::VesperResampler;
use vesper_lib::audio::types::{FilterPhase, FilterRollOff};

const RATE_PAIRS: &[(u32, u32)] = &[
    (44_100, 96_000),
    (44_100, 176_400),
    (48_000, 44_100),
    (96_000, 48_000),
];

fn bessel_i0(x: f64) -> f64 {
    let half = x * 0.5;
    let half_sq = half * half;
    let mut sum = 1.0_f64;
    let mut term = 1.0_f64;
    for k in 1..64 {
        term *= half_sq / ((k * k) as f64);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// High-dynamic-range Kaiser analysis window (β = 16 -> < -150 dB sidelobes) so spectral
/// leakage never masks -120 dB THD+N or image rejection floors.
fn kaiser_analysis_window(n: usize, beta: f64) -> Vec<f64> {
    let inv_i0 = 1.0 / bessel_i0(beta);
    let denom = (n - 1).max(1) as f64;
    (0..n)
        .map(|i| {
            let r = 2.0 * i as f64 / denom - 1.0;
            let arg = (1.0 - r * r).max(0.0).sqrt();
            bessel_i0(beta * arg) * inv_i0
        })
        .collect()
}

/// Computes `(fundamental_rms_db, thdn_db, image_or_spur_db_above_cutoff)` on a steady-state segment.
fn analyze_tone(
    signal: &[f64],
    sample_rate: u32,
    tone_hz: f64,
    cutoff_hz: Option<f64>,
) -> (f64, f64, f64) {
    let n = 16_384.min(signal.len());
    assert!(n >= 4096, "signal too short for spectral analysis: {n}");
    let start = (signal.len() - n) / 2;
    let win = kaiser_analysis_window(n, 16.0);
    let win_sum: f64 = win.iter().sum();

    let mut planner = FftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(n);
    let mut buf: Vec<Complex<f64>> = signal[start..start + n]
        .iter()
        .zip(win.iter())
        .map(|(&s, &w)| Complex::new(s * w, 0.0))
        .collect();
    fft.process(&mut buf);

    let bin_hz = sample_rate as f64 / n as f64;
    let fund_bin = (tone_hz / bin_hz).round() as usize;
    let half = n / 2;
    let guard = 10usize; // Covers Kaiser β=16 mainlobe half-width completely.

    let mut fund_power = 0.0_f64;
    let mut noise_power = 0.0_f64;
    let mut max_image_power = 0.0_f64;

    for (k, c) in buf.iter().enumerate().take(half) {
        if k < 4 {
            continue; // Ignore DC/ultra-low numerical residue.
        }
        let mag2 = c.norm_sqr();
        if k >= fund_bin.saturating_sub(guard) && k <= fund_bin + guard {
            fund_power += mag2;
        } else {
            noise_power += mag2;
            if let Some(cut) = cutoff_hz {
                let f = k as f64 * bin_hz;
                if f > cut {
                    max_image_power = max_image_power.max(mag2);
                }
            }
        }
    }

    // Coherent amplitude recovery (factor 2 for single-sided spectrum).
    let amp_lin = (2.0 * fund_power.sqrt()) / win_sum;
    let fund_db = 20.0 * amp_lin.max(1e-18).log10();
    let thdn_db = 10.0 * (noise_power / fund_power.max(1e-30)).max(1e-30).log10();
    let image_db = 10.0 * (max_image_power / fund_power.max(1e-30)).max(1e-30).log10();
    (fund_db, thdn_db, image_db)
}

fn resample_mono(
    input: &[f64],
    in_rate: u32,
    out_rate: u32,
    phase: FilterPhase,
    split_at: Option<usize>,
) -> Vec<f64> {
    let mut rs = VesperResampler::new(in_rate, out_rate, 1, phase, FilterRollOff::Steep)
        .expect("resampler creation should succeed");
    let mut out = Vec::new();
    if let Some(mid) = split_at {
        rs.process_interleaved(&input[..mid], &mut out)
            .expect("chunk 1 failed");
        rs.process_interleaved(&input[mid..], &mut out)
            .expect("chunk 2 failed");
    } else {
        rs.process_interleaved(input, &mut out)
            .expect("single chunk failed");
    }
    rs.flush(&mut out).expect("flush failed");
    out
}

fn make_sine(rate: u32, frames: usize, freq_hz: f64, amp: f64) -> Vec<f64> {
    (0..frames)
        .map(|i| amp * (2.0 * PI * freq_hz * i as f64 / rate as f64).sin())
        .collect()
}

#[test]
#[ignore = "heavy resampler precision & release throughput benchmark; run with cargo test --release -- --ignored"]
fn resampler_full_precision_and_throughput_report() {
    let mut failures = Vec::<String>::new();

    for &(in_rate, out_rate) in RATE_PAIRS {
        let min_nyq = (in_rate.min(out_rate) as f64) * 0.5;
        let in_frames = (in_rate as usize).max(48_000); // ~1s+ for clean steady state
        let expected_len = ((in_frames as f64) * (out_rate as f64) / (in_rate as f64)).round() as i64;

        for phase in [FilterPhase::LinearPhase, FilterPhase::MinimumPhase] {
            let phase_name = match phase {
                FilterPhase::LinearPhase => "Linear",
                FilterPhase::MinimumPhase => "MinPhs",
            };

            // 1. THD+N & imaging rejection at 1, 10, 18 kHz
            let mut worst_thdn = -200.0_f64;
            let mut worst_image = -200.0_f64;
            let mut len_err = 0_i64;
            for &tone in &[1_000.0, 10_000.0, 18_000.0] {
                if tone > min_nyq * 0.9 {
                    continue;
                }
                let src = make_sine(in_rate, in_frames, tone, 0.5);
                let out = resample_mono(&src, in_rate, out_rate, phase, None);
                len_err = len_err.max((out.len() as i64 - expected_len).abs());

                let img_cutoff = if out_rate > in_rate {
                    Some(in_rate as f64 * 0.5 + 1_500.0)
                } else {
                    None
                };
                let (_fund_db, thdn_db, img_db) = analyze_tone(&out, out_rate, tone, img_cutoff);
                worst_thdn = worst_thdn.max(thdn_db);
                if img_cutoff.is_some() {
                    worst_image = worst_image.max(img_db);
                }
            }

            // 2. Passband ripple up to 0.9 * min_nyquist (normalized to 1 kHz)
            let ref_src = make_sine(in_rate, in_frames, 1_000.0, 0.5);
            let ref_out = resample_mono(&ref_src, in_rate, out_rate, phase, None);
            let (ref_db, _, _) = analyze_tone(&ref_out, out_rate, 1_000.0, None);
            let max_pb = min_nyq * 0.9;
            let mut max_ripple = 0.0_f64;
            for &f in &[200.0, 5_000.0, 12_000.0, 16_000.0, max_pb * 0.96, max_pb] {
                if f > max_pb {
                    continue;
                }
                let src = make_sine(in_rate, in_frames, f, 0.5);
                let out = resample_mono(&src, in_rate, out_rate, phase, None);
                let (gain_db, _, _) = analyze_tone(&out, out_rate, f, None);
                max_ripple = max_ripple.max((gain_db - ref_db).abs());
            }

            // 3. Stopband attenuation (downsampling only)
            let stopband_db = if out_rate < in_rate {
                let stop_tone = (out_rate as f64 * 0.5 * 1.08).min(in_rate as f64 * 0.48);
                let src = make_sine(in_rate, in_frames, stop_tone, 0.5);
                let out = resample_mono(&src, in_rate, out_rate, phase, None);
                let skip = out.len() / 4;
                let end = out.len() - skip;
                let seg = &out[skip..end];
                let rms = (seg.iter().map(|s| s * s).sum::<f64>() / seg.len().max(1) as f64).sqrt();
                let in_rms = 0.5 / 2.0_f64.sqrt();
                20.0 * (rms / in_rms).max(1e-18).log10()
            } else {
                worst_image
            };

            // 4. Gapless 2-chunk vs 1-chunk equivalence
            let short_in = make_sine(in_rate, 12_345, 3_333.0, 0.5);
            let one = resample_mono(&short_in, in_rate, out_rate, phase, None);
            let two = resample_mono(&short_in, in_rate, out_rate, phase, Some(5_111));
            let gapless_diff = if one.len() == two.len() {
                one.iter()
                    .zip(two.iter())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0_f64, f64::max)
            } else {
                f64::INFINITY
            };

            println!(
                "{in_rate:>5}->{out_rate:<6} {phase_name} | THD+N={worst_thdn:>7.2} dB | Stop/Img={stopband_db:>7.2} dB | Ripple=±{max_ripple:.4} dB | LenErr={len_err} | GaplessDiff={gapless_diff:.2e}"
            );

            if worst_thdn > -110.0 {
                failures.push(format!("{in_rate}->{out_rate} {phase_name} THD+N {worst_thdn:.2} dB > -110 dB"));
            }
            if max_ripple > 0.01 {
                failures.push(format!("{in_rate}->{out_rate} {phase_name} ripple {max_ripple:.4} dB > 0.01 dB"));
            }
            if stopband_db > -110.0 {
                failures.push(format!("{in_rate}->{out_rate} {phase_name} stop/img {stopband_db:.2} dB > -110 dB"));
            }
            if out_rate > in_rate && phase == FilterPhase::MinimumPhase && worst_image > -120.0 {
                failures.push(format!("{in_rate}->{out_rate} {phase_name} image {worst_image:.2} dB > -120 dB"));
            }
            if len_err > 1 {
                failures.push(format!("{in_rate}->{out_rate} {phase_name} len_err {len_err} > 1"));
            }
            if gapless_diff >= 1e-9 {
                failures.push(format!("{in_rate}->{out_rate} {phase_name} gapless_diff {gapless_diff:.2e} >= 1e-9"));
            }
        }
    }

    // 5. Minimum-phase pre-ringing check (44.1 -> 176.4 kHz unit impulse)
    let mut impulse = vec![0.0_f64; 4096];
    impulse[2048] = 1.0;
    let imp_out = resample_mono(&impulse, 44_100, 176_400, FilterPhase::MinimumPhase, None);
    let (peak_idx, _) = imp_out
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .expect("impulse output must be non-empty");
    let total_e: f64 = imp_out.iter().map(|s| s * s).sum();
    let far_pre_e: f64 = imp_out[..peak_idx.saturating_sub(24)]
        .iter()
        .map(|s| s * s)
        .sum();
    let neg_pre = imp_out[..peak_idx].iter().copied().fold(0.0_f64, f64::min);
    let pre_ratio = far_pre_e / total_e.max(1e-30);
    println!(
        "MinPhase Impulse 44.1->176.4k | peak_idx={peak_idx} | neg_pre={neg_pre:.3e} | far_pre_ratio={pre_ratio:.3e}"
    );
    if pre_ratio >= 1e-6 {
        failures.push(format!("MinPhase far_pre_ratio {pre_ratio:.3e} >= 1e-6"));
    }

    // 6. Release throughput at 44.1 kHz -> 384 kHz stereo (2s audio)
    let input_stereo: Vec<f64> = (0..44_100 * 2 * 2)
        .map(|i| 0.5 * (2.0 * PI * 1000.0 * (i / 2) as f64 / 44_100.0).sin())
        .collect();
    for phase in [FilterPhase::LinearPhase, FilterPhase::MinimumPhase] {
        let phase_name = match phase {
            FilterPhase::LinearPhase => "Linear",
            FilterPhase::MinimumPhase => "MinPhs",
        };
        let mut rs = VesperResampler::new(44_100, 384_000, 2, phase, FilterRollOff::Steep)
            .expect("384 kHz resampler failed");
        let mut out = Vec::new();
        let start = Instant::now();
        let written = rs
            .process_interleaved(&input_stereo, &mut out)
            .expect("384 kHz process failed");
        let flushed = rs.flush(&mut out).expect("384 kHz flush failed");
        let elapsed = start.elapsed();
        let rt = 2.0 / elapsed.as_secs_f64().max(1e-9);
        println!(
            "Throughput 44.1->384kHz 2ch {phase_name} | frames={} | {:.1} ms ({:.1}x realtime)",
            written + flushed,
            elapsed.as_secs_f64() * 1000.0,
            rt
        );
        if rt <= 10.0 {
            failures.push(format!("384 kHz {phase_name} throughput {rt:.1}x <= 10x realtime"));
        }
    }

    assert!(
        failures.is_empty(),
        "Resampler precision checks failed:\n  - {}",
        failures.join("\n  - ")
    );
}
