//! Comprehensive verification suite for Vesper's Phase 2 Rust Audio Core.

use std::f64::consts::PI;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::HeapRb;
use vesper_lib::audio::analysis::{compute_offline_spectrogram, RealtimeFftAnalyzer, FFT_BANDS};
use vesper_lib::audio::decoder::cue::parse_cue_str;
use vesper_lib::audio::decoder::{open_decoder, open_decoder_with_config};
use vesper_lib::audio::dsp::dither::TpdfDither;
use vesper_lib::audio::dsp::eq::{export_autoeq_txt, parse_autoeq_txt, ParametricEq};
use vesper_lib::audio::dsp::resampler::{resolve_target_sample_rate, VesperResampler};
use vesper_lib::audio::dsp::DspPipeline;
use vesper_lib::audio::memory_play::{try_preload_track, MemoryPreloadResult};
use vesper_lib::audio::output::wasapi_out::{list_output_devices, negotiate_format, open_device};
use vesper_lib::audio::signal_path::{SignalPath, SignalQuality};
use vesper_lib::audio::types::{
    AudioConfig, AudioFormat, CodecKind, DitherMode, DsdMode, DsdPcmConfig, EqBand, EqConfig,
    EqFilterType, FilterPhase, FilterRollOff, OutputMode, ReplayGainMode, StreamFormatDescriptor,
    TrackRequest, UpsamplingMode, VolumeMode,
};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_file(name: &str) -> PathBuf {
    let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join("vesper_audio_tests");
    let _ = fs::create_dir_all(&dir);
    dir.join(format!("{}_{}_{}", std::process::id(), id, name))
}

/// Computes FLAC CRC-8 (polynomial `0x07`).
fn flac_crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            if (crc & 0x80) != 0 {
                crc = (crc << 1) ^ 0x07;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// Computes FLAC CRC-16 (polynomial `0x8005`).
fn flac_crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x8005;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// Writes a valid RFC 9639 stereo FLAC file using verbatim subframes for bit-exact tests.
fn write_verbatim_flac(
    path: &Path,
    sample_rate: u32,
    bit_depth: u16,
    samples_interleaved: &[i32],
) {
    assert_eq!(samples_interleaved.len() % 2, 0, "must be stereo");
    assert!(bit_depth == 16 || bit_depth == 24);
    let total_frames = samples_interleaved.len() / 2;
    let block_size = 512usize;

    let mut out = Vec::<u8>::new();
    // Magic
    out.extend_from_slice(b"fLaC");

    // STREAMINFO metadata block (last=1, type=0, length=34)
    out.push(0x80);
    out.extend_from_slice(&[0x00, 0x00, 0x22]);
    let mut si = [0u8; 34];
    si[0..2].copy_from_slice(&(block_size as u16).to_be_bytes());
    si[2..4].copy_from_slice(&(block_size as u16).to_be_bytes());
    // min/max frame size = 0 (unknown)
    // Next 8 bytes pack: sample_rate (20 bits) | channels-1 (3 bits) | bps-1 (5 bits) | total_samples (36 bits)
    let packed: u64 = ((sample_rate as u64) << 44)
        | (1u64 << 41) // 2 channels - 1
        | (((bit_depth as u64) - 1) << 36)
        | (total_frames as u64);
    si[10..18].copy_from_slice(&packed.to_be_bytes());
    // MD5 signature left zeroed (valid per spec)
    out.extend_from_slice(&si);

    // Emit fixed-block frames
    let mut frame_num = 0u64;
    let mut pos = 0usize;
    while pos < total_frames {
        let frames_in_block = (total_frames - pos).min(block_size);
        // Sync code 0x3FFE (14 bits) + reserved(0) + fixed blocking(0)
        // Block size code (7=16-bit n-1) + sample rate code (0=from STREAMINFO)
        // Channel assignment (0x01=independent 2ch) | sample size (0=from STREAMINFO) | reserved 0
        let mut frame = vec![0xFF, 0xF8, 0x70, 0x10];

        // UTF-8 coded frame number (supports up to 127 frames easily, use 2-byte if >= 128)
        if frame_num < 0x80 {
            frame.push(frame_num as u8);
        } else {
            frame.push(0xC0 | ((frame_num >> 6) as u8));
            frame.push(0x80 | ((frame_num & 0x3F) as u8));
        }

        // 16-bit block size - 1
        frame.extend_from_slice(&((frames_in_block - 1) as u16).to_be_bytes());

        // CRC-8 over frame header
        let crc8 = flac_crc8(&frame);
        frame.push(crc8);

        // Two VERBATIM subframes (header byte = 0b0_000001_0 = 0x02, no wasted bits)
        for ch in 0..2 {
            frame.push(0x02);
            for f in 0..frames_in_block {
                let s = samples_interleaved[(pos + f) * 2 + ch];
                if bit_depth == 16 {
                    frame.extend_from_slice(&(s as i16).to_be_bytes());
                } else {
                    let b = s.to_be_bytes();
                    frame.extend_from_slice(&b[1..4]); // 24-bit big-endian
                }
            }
        }

        // Frame footer CRC-16
        let crc16 = flac_crc16(&frame);
        frame.extend_from_slice(&crc16.to_be_bytes());

        out.extend_from_slice(&frame);
        pos += frames_in_block;
        frame_num += 1;
    }

    let mut file = File::create(path).expect("create temp FLAC");
    file.write_all(&out).expect("write temp FLAC");
}

/// Generates a minimal stereo DSD64 `.dsf` file for DoP and FIR PCM tests.
fn write_test_dsf(path: &Path, block_size: u32, num_blocks: usize) {
    let channels = 2u32;
    let dsd_rate = 2_822_400u32;
    let bytes_per_ch = (block_size as usize) * num_blocks;
    let data_bytes = (bytes_per_ch * channels as usize) as u64;
    let sample_count = (bytes_per_ch as u64) * 8;
    let total_size = 28 + 52 + 12 + data_bytes;

    let mut out = Vec::<u8>::with_capacity(total_size as usize);
    // `DSD ` chunk (28 bytes)
    out.extend_from_slice(b"DSD ");
    out.extend_from_slice(&28u64.to_le_bytes());
    out.extend_from_slice(&total_size.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes()); // no metadata pointer

    // `fmt ` chunk (52 bytes)
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&52u64.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes()); // format version 1
    out.extend_from_slice(&0u32.to_le_bytes()); // format ID 0 (DSD raw)
    out.extend_from_slice(&2u32.to_le_bytes()); // channel type 2 (stereo)
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&dsd_rate.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes()); // bits per sample = 1
    out.extend_from_slice(&sample_count.to_le_bytes());
    out.extend_from_slice(&block_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // reserved

    // `data` chunk
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(12 + data_bytes).to_le_bytes());

    // Alternating high-density PDM pattern representing a soft mid-scale signal.
    for _blk in 0..num_blocks {
        // Left channel block
        for i in 0..block_size as usize {
            out.push(if i % 4 < 2 { 0x99 } else { 0xAA });
        }
        // Right channel block
        for i in 0..block_size as usize {
            out.push(if i % 4 < 2 { 0x66 } else { 0x55 });
        }
    }

    let mut file = File::create(path).expect("create temp DSF");
    file.write_all(&out).expect("write temp DSF");
}

fn generate_stereo_sine_i32(sample_rate: u32, frames: usize, freq_hz: f64, bit_depth: u16) -> Vec<i32> {
    let amp = if bit_depth == 16 { 20_000.0 } else { 4_000_000.0 };
    let mut out = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f64 / sample_rate as f64;
        let v = (2.0 * PI * freq_hz * t).sin();
        let s = (v * amp).round() as i32;
        out.push(s);
        out.push(-s);
    }
    out
}

#[test]
fn flac_decode_bit_exact_16bit_44k1_and_24bit_96k() {
    let src16 = generate_stereo_sine_i32(44_100, 2048, 1000.0, 16);
    let path16 = temp_file("bit_exact_16_44k1.flac");
    write_verbatim_flac(&path16, 44_100, 16, &src16);

    let mut dec16 = open_decoder(&TrackRequest::from_path(&path16), DsdMode::DoP).unwrap();
    assert_eq!(dec16.format().codec, CodecKind::Flac);
    assert_eq!(dec16.format().sample_rate, 44_100);
    assert_eq!(dec16.format().bit_depth, 16);

    let (mut f64_buf, mut i32_buf) = (Vec::new(), Vec::new());
    let mut decoded16 = Vec::new();
    while dec16.decode_next(&mut f64_buf, &mut i32_buf).unwrap() > 0 {
        decoded16.extend_from_slice(&i32_buf);
    }
    assert_eq!(decoded16, src16, "16-bit/44.1kHz FLAC must decode bit-exactly");

    let src24 = generate_stereo_sine_i32(96_000, 2048, 1000.0, 24);
    let path24 = temp_file("bit_exact_24_96k.flac");
    write_verbatim_flac(&path24, 96_000, 24, &src24);

    let mut dec24 = open_decoder(&TrackRequest::from_path(&path24), DsdMode::DoP).unwrap();
    assert_eq!(dec24.format().sample_rate, 96_000);
    assert_eq!(dec24.format().bit_depth, 24);

    let mut decoded24 = Vec::new();
    while dec24.decode_next(&mut f64_buf, &mut i32_buf).unwrap() > 0 {
        decoded24.extend_from_slice(&i32_buf);
    }
    assert_eq!(decoded24, src24, "24-bit/96kHz FLAC must decode bit-exactly");

    let _ = fs::remove_file(path16);
    let _ = fs::remove_file(path24);
}

#[test]
fn resampler_upsampling_2x_4x_fixed_and_fallback_notice() {
    let dac_rates = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];
    assert_eq!(
        resolve_target_sample_rate(44_100, UpsamplingMode::Off, &dac_rates),
        (44_100, None)
    );
    assert_eq!(
        resolve_target_sample_rate(44_100, UpsamplingMode::Integer2x, &dac_rates),
        (88_200, None)
    );
    assert_eq!(
        resolve_target_sample_rate(48_000, UpsamplingMode::Integer4x, &dac_rates),
        (192_000, None)
    );
    let (capped, notice) =
        resolve_target_sample_rate(48_000, UpsamplingMode::FixedRate(384_000), &dac_rates);
    assert_eq!(capped, 192_000);
    assert!(notice.is_some(), "should emit fallback toast notice when DAC lacks 384 kHz");

    // Actually resample a 1 kHz sine from 44.1 kHz -> 88.2 kHz and verify frequency via FFT.
    let mut resampler = VesperResampler::new(
        44_100,
        88_200,
        2,
        FilterPhase::LinearPhase,
        FilterRollOff::Steep,
    )
    .unwrap();
    let in_frames = 4096usize;
    let mut input = Vec::with_capacity(in_frames * 2);
    for i in 0..in_frames {
        let s = (2.0 * PI * 1000.0 * i as f64 / 44_100.0).sin() * 0.7;
        input.push(s);
        input.push(s);
    }
    let mut output = Vec::new();
    let written = resampler.process_interleaved(&input, &mut output).unwrap();
    assert!(written > 6000, "2x upsampling should produce roughly 2x frames");

    let mut fft = RealtimeFftAnalyzer::new(88_200);
    let tail_mono: Vec<f32> = output
        .as_chunks::<2>()
        .0
        .iter()
        .skip(written / 2)
        .take(2048)
        .map(|f| f[0] as f32)
        .collect();
    fft.push_samples(&tail_mono);
    let peak_hz = fft.dominant_frequency_hz();
    assert!(
        (peak_hz - 1000.0).abs() < 60.0,
        "resampled dominant frequency should stay near 1000 Hz, got {peak_hz}"
    );
}

#[test]
fn resampler_linear_vs_minimum_phase_impulse_response() {
    let lin = VesperResampler::filter_phase_impulse(65, FilterPhase::LinearPhase, FilterRollOff::Steep);
    let min = VesperResampler::filter_phase_impulse(65, FilterPhase::MinimumPhase, FilterRollOff::Steep);

    // Linear phase impulse peak sits symmetrically at center (index 32).
    let lin_peak = lin
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().partial_cmp(&b.1.abs()).unwrap())
        .unwrap()
        .0;
    assert_eq!(lin_peak, 32, "linear phase peak should be centered");

    // Minimum phase concentrates energy near the causal front of the impulse.
    let min_peak = min
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().partial_cmp(&b.1.abs()).unwrap())
        .unwrap()
        .0;
    assert!(
        min_peak < lin_peak,
        "minimum phase peak ({min_peak}) must precede linear phase peak ({lin_peak})"
    );

    // Real resampler impulse response check (44.1 kHz -> 176.4 kHz):
    // True polyphase minimum-phase must have virtually zero pre-ringing before peak.
    let imp_idx = 2048usize;
    let total_in = 4096usize;
    let mut impulse = vec![0.0f64; total_in];
    impulse[imp_idx] = 1.0;

    let mut min_rs = VesperResampler::new(
        44_100,
        176_400,
        1,
        FilterPhase::MinimumPhase,
        FilterRollOff::Steep,
    )
    .unwrap();
    let mut min_out = Vec::new();
    min_rs.process_interleaved(&impulse, &mut min_out).unwrap();
    min_rs.flush(&mut min_out).unwrap();

    let (min_out_peak_idx, _) = min_out
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().partial_cmp(&b.1.abs()).unwrap())
        .unwrap();
    let total_energy_min: f64 = min_out.iter().map(|s| s * s).sum();

    // Linear-phase reference for contrast.
    let mut lin_rs = VesperResampler::new(
        44_100,
        176_400,
        1,
        FilterPhase::LinearPhase,
        FilterRollOff::Steep,
    )
    .unwrap();
    let mut lin_out = Vec::new();
    lin_rs.process_interleaved(&impulse, &mut lin_out).unwrap();
    lin_rs.flush(&mut lin_out).unwrap();

    let (lin_out_peak_idx, _) = lin_out
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().partial_cmp(&b.1.abs()).unwrap())
        .unwrap();

    // True polyphase minimum-phase must exhibit zero oscillatory pre-ringing before peak:
    // every pre-peak sample stays non-negative (strictly causal rise) and energy before the
    // causal main lobe (`peak - 12` output samples at 4x) is virtually zero (< 0.1%).
    let min_pre_slice = &min_out[..min_out_peak_idx];
    let min_pre_neg = min_pre_slice.iter().copied().fold(0.0_f64, f64::min);
    let min_far_pre_energy: f64 = min_out[..min_out_peak_idx.saturating_sub(12)]
        .iter()
        .map(|s| s * s)
        .sum();
    let min_far_pre_ratio = min_far_pre_energy / total_energy_min.max(1e-18);

    // Linear-phase reference exhibits substantial negative pre-ringing before its peak.
    let lin_pre_slice = &lin_out[..lin_out_peak_idx];
    let lin_pre_neg = lin_pre_slice.iter().copied().fold(0.0_f64, f64::min);

    assert!(
        min_pre_neg > -1e-3,
        "true polyphase minimum-phase must have zero negative pre-ringing before peak, got min={min_pre_neg:.5}"
    );
    assert!(
        min_far_pre_ratio < 0.001,
        "true polyphase minimum-phase energy before causal main lobe must be < 0.1%, got {:.4}%",
        min_far_pre_ratio * 100.0
    );
    assert!(
        lin_pre_neg < -0.1,
        "linear-phase reference should exhibit negative pre-ringing sidelobes, got min={lin_pre_neg:.5}"
    );
    // Linear-phase output is now delay-compensated so its peak lands at exact `imp_idx * 4`.
    let expected_peak = (imp_idx * 4) as i64;
    assert!(
        (lin_out_peak_idx as i64 - expected_peak).abs() <= 2,
        "delay-compensated linear-phase peak ({lin_out_peak_idx}) should land at {expected_peak} (±2)"
    );
    // Minimum-phase has tiny causal group delay (only ~17 samples @ 176.4 kHz = < 0.1 ms).
    assert!(
        min_out_peak_idx >= imp_idx * 4 && min_out_peak_idx <= imp_idx * 4 + 48,
        "minimum-phase causal peak ({min_out_peak_idx}) should sit right after {expected_peak}"
    );

    // Verify MinimumPhase sine-wave accuracy at 44.1 -> 384 kHz (non-integer cross-family ratio).
    let mut sine_rs = VesperResampler::new(
        44_100,
        384_000,
        2,
        FilterPhase::MinimumPhase,
        FilterRollOff::Steep,
    )
    .unwrap();
    let mut sine_in = Vec::with_capacity(4096 * 2);
    for i in 0..4096 {
        let s = (2.0 * PI * 1000.0 * i as f64 / 44_100.0).sin() * 0.7;
        sine_in.push(s);
        sine_in.push(s);
    }
    let mut sine_out = Vec::new();
    let written = sine_rs.process_interleaved(&sine_in, &mut sine_out).unwrap();
    let mut fft = RealtimeFftAnalyzer::new(384_000);
    let tail_mono: Vec<f32> = sine_out
        .as_chunks::<2>()
        .0
        .iter()
        .skip(written / 2)
        .take(4096)
        .map(|f| f[0] as f32)
        .collect();
    fft.push_samples(&tail_mono);
    let peak_hz = fft.dominant_frequency_hz();
    assert!(
        (peak_hz - 1000.0).abs() < 120.0,
        "minimum-phase 44.1->384 kHz dominant frequency should stay near 1000 Hz, got {peak_hz}"
    );
}

#[test]
fn tpdf_dither_bounds_and_quantization() {
    let mut dither = TpdfDither::new(DitherMode::Tpdf);
    let mut min_n = f64::INFINITY;
    let mut max_n = f64::NEG_INFINITY;
    for _ in 0..20_000 {
        let n = dither.next_tpdf_lsb();
        assert!((-1.0..=1.0).contains(&n), "TPDF noise must stay within ±1 LSB");
        min_n = min_n.min(n);
        max_n = max_n.max(n);
    }
    assert!(min_n < -0.7 && max_n > 0.7, "TPDF distribution should span ±1 LSB");
    assert_eq!(dither.quantize_i16(1.5), i16::MAX);
    assert_eq!(dither.quantize_i16(-1.5), i16::MIN);
    assert_eq!(dither.quantize_i24(1.5), 8_388_607);
    assert_eq!(dither.quantize_i24(-1.5), -8_388_608);
}

#[test]
fn parametric_eq_boost_cut_and_autoeq_roundtrip() {
    let autoeq_text = "\
Preamp: -4.5 dB
Filter 1: ON LSC Fc 105 Hz Gain 4.0 dB Q 0.70
Filter 2: ON PK Fc 1000 Hz Gain 6.0 dB Q 1.41
Filter 3: OFF PK Fc 4000 Hz Gain -3.0 dB Q 2.00
Filter 4: ON HSC Fc 10000 Hz Gain -2.5 dB Q 0.71
";
    let parsed = parse_autoeq_txt(autoeq_text).unwrap();
    assert_eq!(parsed.bands.len(), 4);
    assert!((parsed.preamp_db - (-4.5)).abs() < 1e-6);

    let exported = export_autoeq_txt(&parsed);
    let reparsed = parse_autoeq_txt(&exported).unwrap();
    assert_eq!(reparsed.bands.len(), 4);
    assert!((reparsed.bands[1].gain_db - 6.0).abs() < 1e-2);

    // Measure 1 kHz RMS gain of a +6 dB peaking filter at 1 kHz (preamp 0 dB).
    let cfg = EqConfig {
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
    let mut eq = ParametricEq::new(&cfg, 48_000, 1);
    let mut sig: Vec<f64> = (0..4096)
        .map(|i| 0.25 * (2.0 * PI * 1000.0 * i as f64 / 48_000.0).sin())
        .collect();
    let in_rms = (sig[2048..].iter().map(|s| s * s).sum::<f64>() / 2048.0).sqrt();
    eq.process_in_place(&mut sig);
    let out_rms = (sig[2048..].iter().map(|s| s * s).sum::<f64>() / 2048.0).sqrt();
    let db_change = 20.0 * (out_rms / in_rms).log10();
    assert!(
        (db_change - 6.0).abs() < 0.4,
        "expected ~+6 dB boost at 1 kHz, got {db_change:+.2} dB"
    );
}

#[test]
fn cue_sheet_parse_and_virtual_track_decode() {
    let flac_path = temp_file("album_image.flac");
    // 2 seconds @ 44.1 kHz
    let pcm = generate_stereo_sine_i32(44_100, 88_200, 440.0, 16);
    write_verbatim_flac(&flac_path, 44_100, 16, &pcm);

    let file_name = flac_path.file_name().unwrap().to_string_lossy();
    let cue_text = format!(
        "PERFORMER \"Test Artist\"\n\
         TITLE \"Test Album\"\n\
         FILE \"{file_name}\" WAVE\n\
           TRACK 01 AUDIO\n\
             TITLE \"Intro\"\n\
             INDEX 01 00:00:00\n\
           TRACK 02 AUDIO\n\
             TITLE \"Part Two\"\n\
             INDEX 00 00:00:70\n\
             INDEX 01 00:01:00\n"
    );
    let sheet = parse_cue_str(&cue_text, flac_path.parent().unwrap()).unwrap();
    assert_eq!(sheet.tracks.len(), 2);
    assert_eq!(sheet.tracks[0].end_frames, Some(75));

    let req1 = sheet.tracks[0].to_track_request(44_100);
    let mut dec1 = open_decoder(&req1, DsdMode::DoP).unwrap();
    let (mut f64_buf, mut i32_buf) = (Vec::new(), Vec::new());
    let mut frames = 0usize;
    loop {
        let n = dec1.decode_next(&mut f64_buf, &mut i32_buf).unwrap();
        if n == 0 {
            break;
        }
        frames += n;
    }
    assert_eq!(frames, 44_100, "CUE Track 01 should stop exactly at 1.00s");

    let _ = fs::remove_file(flac_path);
}

#[test]
fn dsf_dop_v11_markers_and_pcm_decimation() {
    let dsf_path = temp_file("test_dsd64.dsf");
    write_test_dsf(&dsf_path, 4096, 2);

    // DoP v1.1 mode: verify carrier rate (176.4 kHz) and alternating 0x05 / 0xFA marker bytes.
    let mut dop_dec = open_decoder(&TrackRequest::from_path(&dsf_path), DsdMode::DoP).unwrap();
    assert!(dop_dec.is_dop());
    assert_eq!(dop_dec.format().sample_rate, 176_400);
    let (mut f64_buf, mut i32_buf) = (Vec::new(), Vec::new());
    let n_dop = dop_dec.decode_next(&mut f64_buf, &mut i32_buf).unwrap();
    assert!(n_dop > 16);
    for frame_idx in 0..8 {
        let l = i32_buf[frame_idx * 2] as u32;
        let marker = (l >> 16) & 0xFF;
        let expected = if frame_idx % 2 == 0 { 0x05 } else { 0xFA };
        assert_eq!(marker, expected, "frame {frame_idx} DoP marker mismatch");
    }

    // DSD-to-PCM mode: verify default 176.4 kHz multi-stage output and finite normalized samples.
    let mut pcm_dec = open_decoder(&TrackRequest::from_path(&dsf_path), DsdMode::Pcm).unwrap();
    assert!(!pcm_dec.is_dop());
    assert_eq!(pcm_dec.format().sample_rate, 176_400);
    let n_pcm = pcm_dec.decode_next(&mut f64_buf, &mut i32_buf).unwrap();
    assert!(n_pcm > 0);
    assert!(f64_buf.iter().all(|v| v.is_finite() && (-1.0..=1.0).contains(v)));

    let _ = fs::remove_file(dsf_path);
}

#[test]
fn signal_path_classification_bitperfect_enhanced_shared() {
    let source = AudioFormat {
        codec: CodecKind::Flac,
        sample_rate: 96_000,
        channels: 2,
        bit_depth: 24,
        total_frames: Some(96_000 * 180),
        bitrate_kbps: Some(3120),
        is_dop: false,
        is_native_dsd: false,
        dsd_rate: None,
    };
    let wire24_96 = StreamFormatDescriptor {
        sample_rate: 96_000,
        channels: 2,
        bits_per_sample: 32,
        valid_bits_per_sample: 24,
        is_float: false,
        is_dop: false,
        is_native_dsd: false,
    };
    let cfg = AudioConfig::default();

    let bp = SignalPath::build(
        &source,
        &cfg,
        96_000,
        wire24_96,
        "Test DAC",
        OutputMode::WasapiExclusive,
        true,
    );
    assert_eq!(bp.classification, SignalQuality::BitPerfect);

    let mut cfg_up = cfg.clone();
    cfg_up.dsp.upsampling = UpsamplingMode::Integer2x;
    cfg_up.dsp.replay_gain = ReplayGainMode::Track;
    let wire24_192 = StreamFormatDescriptor {
        sample_rate: 192_000,
        ..wire24_96
    };
    let enh = SignalPath::build(
        &source,
        &cfg_up,
        192_000,
        wire24_192,
        "Test DAC",
        OutputMode::WasapiExclusive,
        false,
    );
    assert_eq!(enh.classification, SignalQuality::Enhanced);
    assert!(enh.nodes.iter().any(|n| n.stage == "Resampler"));

    let shared = SignalPath::build(
        &source,
        &cfg,
        48_000,
        StreamFormatDescriptor {
            sample_rate: 48_000,
            is_float: true,
            ..wire24_96
        },
        "Speakers",
        OutputMode::WasapiShared,
        false,
    );
    assert_eq!(shared.classification, SignalQuality::Shared);
}

#[test]
fn ringbuf_gapless_and_sample_rate_switch_pipeline() {
    let p44 = temp_file("switch_44k1_16.flac");
    let p96 = temp_file("switch_96k_24.flac");
    write_verbatim_flac(&p44, 44_100, 16, &generate_stereo_sine_i32(44_100, 1024, 440.0, 16));
    write_verbatim_flac(&p96, 96_000, 24, &generate_stereo_sine_i32(96_000, 1024, 1000.0, 24));

    let rb = HeapRb::<u8>::new(65_536);
    let (mut prod, mut cons) = rb.split();
    let cfg = AudioConfig::default();

    let (mut f64_buf, mut i32_buf) = (Vec::new(), Vec::new());
    let (mut wire_buf, mut fft_buf) = (Vec::new(), Vec::new());

    // Stream 1: 44.1 kHz / 16-bit bit-exact
    let req1 = TrackRequest::from_path(&p44);
    let mut dec1 = open_decoder(&req1, DsdMode::DoP).unwrap();
    let wire1 = StreamFormatDescriptor {
        sample_rate: 44_100,
        channels: 2,
        bits_per_sample: 16,
        valid_bits_per_sample: 16,
        is_float: false,
        is_dop: false,
        is_native_dsd: false,
    };
    let mut dsp1 = DspPipeline::new(
        dec1.format(),
        &req1,
        &cfg,
        44_100,
        wire1,
        OutputMode::WasapiExclusive,
    )
    .unwrap();
    assert!(dsp1.is_bypass_active());
    let mut bytes_written_1 = 0usize;
    while dec1.decode_next(&mut f64_buf, &mut i32_buf).unwrap() > 0 {
        dsp1.process(&f64_buf, &i32_buf, &mut wire_buf, &mut fft_buf).unwrap();
        bytes_written_1 += prod.push_slice(&wire_buf);
    }
    assert_eq!(bytes_written_1, 1024 * 2 * 2);
    let mut drained = vec![0u8; bytes_written_1];
    assert_eq!(cons.pop_slice(&mut drained), bytes_written_1);

    // Switch seamlessly to Stream 2: 96 kHz / 24-in-32 bit-exact
    let req2 = TrackRequest::from_path(&p96);
    let mut dec2 = open_decoder(&req2, DsdMode::DoP).unwrap();
    let wire2 = StreamFormatDescriptor {
        sample_rate: 96_000,
        channels: 2,
        bits_per_sample: 32,
        valid_bits_per_sample: 24,
        is_float: false,
        is_dop: false,
        is_native_dsd: false,
    };
    let mut dsp2 = DspPipeline::new(
        dec2.format(),
        &req2,
        &cfg,
        96_000,
        wire2,
        OutputMode::WasapiExclusive,
    )
    .unwrap();
    assert!(dsp2.is_bypass_active());
    let mut bytes_written_2 = 0usize;
    while dec2.decode_next(&mut f64_buf, &mut i32_buf).unwrap() > 0 {
        dsp2.process(&f64_buf, &i32_buf, &mut wire_buf, &mut fft_buf).unwrap();
        bytes_written_2 += prod.push_slice(&wire_buf);
    }
    assert_eq!(bytes_written_2, 1024 * 2 * 4);

    let _ = fs::remove_file(p44);
    let _ = fs::remove_file(p96);
}

#[test]
fn wasapi_list_devices_and_probe_safe() {
    // Must never panic even on headless VMs or machines without audio endpoints.
    match list_output_devices() {
        Ok(devices) => {
            println!("Detected {} WASAPI render device(s):", devices.len());
            for d in &devices {
                println!(
                    "  - {} (default={}, mix={}Hz/{}ch, exclusive_rates={:?})",
                    d.name, d.is_default, d.mix_rate, d.mix_channels, d.supported_exclusive_rates
                );
            }
            if let Ok((dev, id, name)) = open_device(None) {
                let neg = negotiate_format(
                    &dev,
                    &id,
                    &name,
                    48_000,
                    24,
                    2,
                    false,
                    OutputMode::WasapiExclusive,
                );
                assert!(neg.is_ok(), "format negotiation should safely succeed or fall back");
            }
        }
        Err(e) => {
            println!("WASAPI enumeration skipped in headless env: {e}");
        }
    }
}

#[test]
fn realtime_fft_and_offline_spectrogram_peak_accuracy() {
    let mut fft = RealtimeFftAnalyzer::new(48_000);
    let sine: Vec<f32> = (0..4096)
        .map(|i| (2.0 * PI as f32 * 1000.0 * i as f32 / 48_000.0).sin() * 0.8)
        .collect();
    fft.push_samples(&sine);
    let dominant = fft.dominant_frequency_hz();
    assert!(
        (dominant - 1000.0).abs() < 35.0,
        "expected FFT peak near 1000 Hz, got {dominant}"
    );
    let mut bars = [0u8; FFT_BANDS];
    fft.compute_bands(&mut bars);
    fft.compute_bands(&mut bars);
    assert!(bars.iter().any(|&b| b > 150), "active 1 kHz sine should light FFT bands");

    let flac_path = temp_file("spec_44k1.flac");
    // Use in-phase stereo so mono downmix does not cancel L = -R.
    let spec_samples: Vec<i32> = (0..8192)
        .flat_map(|i| {
            let s = ((2.0 * PI * 4000.0 * i as f64 / 44_100.0).sin() * 20_000.0).round() as i32;
            [s, s]
        })
        .collect();
    write_verbatim_flac(&flac_path, 44_100, 16, &spec_samples);
    let spec = compute_offline_spectrogram(&flac_path, 32, 64).unwrap();
    assert_eq!(spec.bins.len(), 32 * 64);
    assert_eq!(spec.sample_rate, 44_100);
    assert!(spec.bins.iter().any(|&b| b > 180));

    let _ = fs::remove_file(flac_path);
}

#[test]
fn bit_perfect_end_to_end_16_and_24_bit_streaming_and_memory_play() {
    fn bypass_config() -> AudioConfig {
        let mut cfg = AudioConfig {
            output_mode: OutputMode::WasapiExclusive,
            volume_mode: VolumeMode::FixedFullScale,
            exclusive_volume_linear: 1.0,
            ..Default::default()
        };
        cfg.dsp.hard_bypass = true;
        cfg.dsp.upsampling = UpsamplingMode::Off;
        cfg.dsp.replay_gain = ReplayGainMode::Off;
        cfg.dsp.eq.enabled = false;
        cfg.dsp.convolution.enabled = false;
        cfg.dsp.headroom_db = 0.0;
        cfg
    }

    fn run_wire_bytes(
        path: &Path,
        wire: StreamFormatDescriptor,
        use_memory_play: bool,
    ) -> Vec<u8> {
        let req = TrackRequest::from_path(path);
        let cfg = bypass_config();
        let mut dec = open_decoder_with_config(&req, DsdMode::DoP, DsdPcmConfig::default())
            .expect("open decoder");
        if use_memory_play {
            match try_preload_track(dec.as_mut(), 16 * 1024 * 1024).expect("preload track") {
                MemoryPreloadResult::Cached { decoder, .. } => dec = decoder,
                MemoryPreloadResult::SkippedOverBudget { .. } => {
                    panic!("test FLAC must fit inside 16 MiB budget");
                }
            }
        }
        let mut dsp = DspPipeline::new(
            dec.format(),
            &req,
            &cfg,
            dec.format().sample_rate,
            wire,
            OutputMode::WasapiExclusive,
        )
        .expect("build bypass DSP pipeline");
        assert!(dsp.is_bypass_active(), "Bit-Perfect bypass must stay active");

        let (mut f64_buf, mut i32_buf) = (Vec::new(), Vec::new());
        let (mut wire_chunk, mut fft_buf) = (Vec::new(), Vec::new());
        let mut all_wire = Vec::new();
        while dec.decode_next(&mut f64_buf, &mut i32_buf).expect("decode") > 0 {
            dsp.process(&f64_buf, &i32_buf, &mut wire_chunk, &mut fft_buf)
                .expect("process bypass");
            all_wire.extend_from_slice(&wire_chunk);
        }
        dsp.flush(&mut wire_chunk, &mut fft_buf).expect("flush bypass");
        assert!(wire_chunk.is_empty(), "bypass flush must emit 0 bytes");
        all_wire
    }

    // 16-bit stereo pattern exercising min, max, ±1 LSB, alternating signs and zero.
    let pattern16: Vec<i32> = (0..1024)
        .flat_map(|i| {
            let l = match i % 8 {
                0 => 0,
                1 => 1,
                2 => -1,
                3 => i16::MAX as i32,
                4 => i16::MIN as i32,
                5 => 0x5555,
                6 => -0x5556,
                _ => ((i * 73) % 65_536) - 32_768,
            };
            let r = -l.clamp(-32_767, 32_767);
            [l, r]
        })
        .collect();
    let p16 = temp_file("bp_e2e_16.flac");
    write_verbatim_flac(&p16, 44_100, 16, &pattern16);
    let wire16 = StreamFormatDescriptor {
        sample_rate: 44_100,
        channels: 2,
        bits_per_sample: 16,
        valid_bits_per_sample: 16,
        is_float: false,
        is_dop: false,
        is_native_dsd: false,
    };
    for use_mem in [false, true] {
        let bytes = run_wire_bytes(&p16, wire16, use_mem);
        assert_eq!(bytes.len(), pattern16.len() * 2);
        let unpacked: Vec<i32> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c) as i32)
            .collect();
        assert_eq!(
            unpacked, pattern16,
            "16-bit bit-perfect mismatch (memory_play={use_mem})"
        );
    }

    // 24-bit stereo pattern exercising full 24-bit extremes and ±1 LSB precision.
    let pattern24: Vec<i32> = (0..1024)
        .flat_map(|i| {
            let l = match i % 8 {
                0 => 0,
                1 => 1,
                2 => -1,
                3 => 8_388_607,
                4 => -8_388_608,
                5 => 0x55_AA_55,
                6 => -0x2A_55_AA,
                _ => ((i * 19_997) % 16_777_216) - 8_388_608,
            };
            let r = -l.clamp(-8_388_607, 8_388_607);
            [l, r]
        })
        .collect();
    let p24 = temp_file("bp_e2e_24.flac");
    write_verbatim_flac(&p24, 96_000, 24, &pattern24);

    let wire24_packed = StreamFormatDescriptor {
        sample_rate: 96_000,
        channels: 2,
        bits_per_sample: 24,
        valid_bits_per_sample: 24,
        is_float: false,
        is_dop: false,
        is_native_dsd: false,
    };
    let wire24_in_32 = StreamFormatDescriptor {
        sample_rate: 96_000,
        channels: 2,
        bits_per_sample: 32,
        valid_bits_per_sample: 24,
        is_float: false,
        is_dop: false,
        is_native_dsd: false,
    };
    let wire32 = StreamFormatDescriptor {
        sample_rate: 96_000,
        channels: 2,
        bits_per_sample: 32,
        valid_bits_per_sample: 32,
        is_float: false,
        is_dop: false,
        is_native_dsd: false,
    };

    for use_mem in [false, true] {
        // I24Packed (3 bytes/sample LE, sign-extended from 24-bit).
        let b_packed = run_wire_bytes(&p24, wire24_packed, use_mem);
        assert_eq!(b_packed.len(), pattern24.len() * 3);
        let u_packed: Vec<i32> = b_packed
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8)
            .collect();
        assert_eq!(
            u_packed, pattern24,
            "24-bit packed bit-perfect mismatch (memory_play={use_mem})"
        );

        // I24In32 (4 bytes/sample LE, upper 24 bits valid, low byte strictly 0).
        let b_in32 = run_wire_bytes(&p24, wire24_in_32, use_mem);
        assert_eq!(b_in32.len(), pattern24.len() * 4);
        for (idx, chunk) in b_in32.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(chunk[0], 0, "I24In32 LSB padding must remain 0 at sample {idx}");
            assert_eq!(
                i32::from_le_bytes(*chunk) >> 8,
                pattern24[idx],
                "I24In32 bit-perfect mismatch at sample {idx} (memory_play={use_mem})"
            );
        }

        // I32 container carrying exact 24-bit left-aligned samples.
        let b_i32 = run_wire_bytes(&p24, wire32, use_mem);
        assert_eq!(b_i32.len(), pattern24.len() * 4);
        let u_i32: Vec<i32> = b_i32
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| i32::from_le_bytes(*c) >> 8)
            .collect();
        assert_eq!(
            u_i32, pattern24,
            "24-in-I32 bit-perfect mismatch (memory_play={use_mem})"
        );
    }

    let _ = fs::remove_file(p16);
    let _ = fs::remove_file(p24);
}
