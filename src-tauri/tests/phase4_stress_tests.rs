//! Phase 4 stress, hot-switching, DAC disconnect recovery, and memory stability tests.

use std::f64::consts::PI;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::HeapRb;
use vesper_lib::audio::analysis::{RealtimeFftAnalyzer, FFT_BANDS};
use vesper_lib::audio::dsp::DspPipeline;
use vesper_lib::audio::output::device_monitor::DeviceMonitor;
use vesper_lib::audio::types::{
    AudioConfig, AudioEngineEvent, AudioFormat, CodecKind, DitherMode, EqBand, EqConfig,
    EqFilterType, OutputMode, PlaybackState, StreamFormatDescriptor, TrackRequest, UpsamplingMode,
};
use vesper_lib::audio::AudioEngine;

static STRESS_COUNTER: AtomicU64 = AtomicU64::new(0);
/// Exclusive WASAPI tests cannot share the same physical DAC concurrently.
static HARDWARE_LOCK: Mutex<()> = Mutex::new(());

fn has_audio_render_device() -> bool {
    vesper_lib::audio::output::wasapi_out::list_output_devices()
        .map(|d| !d.is_empty())
        .unwrap_or(false)
}

fn temp_flac(name: &str) -> PathBuf {
    let id = STRESS_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join("vesper_phase4_tests");
    let _ = fs::create_dir_all(&dir);
    dir.join(format!("{}_{}_{}", std::process::id(), id, name))
}

fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if (crc & 0x80) != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if (crc & 0x8000) != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn write_stereo_flac_16(path: &Path, sample_rate: u32, seconds: usize) {
    let total_frames = sample_rate as usize * seconds;
    let block_size = 512usize;
    let mut out = Vec::with_capacity(total_frames * 4 + 1024);
    out.extend_from_slice(b"fLaC");
    out.push(0x80);
    out.extend_from_slice(&[0x00, 0x00, 0x22]);
    let mut si = [0u8; 34];
    si[0..2].copy_from_slice(&(block_size as u16).to_be_bytes());
    si[2..4].copy_from_slice(&(block_size as u16).to_be_bytes());
    let packed: u64 = ((sample_rate as u64) << 44)
        | (1u64 << 41)
        | (15u64 << 36)
        | (total_frames as u64);
    si[10..18].copy_from_slice(&packed.to_be_bytes());
    out.extend_from_slice(&si);

    let mut frame_num = 0u64;
    let mut pos = 0usize;
    while pos < total_frames {
        let n = (total_frames - pos).min(block_size);
        let mut frame = vec![0xFF, 0xF8, 0x70, 0x10];
        if frame_num < 0x80 {
            frame.push(frame_num as u8);
        } else if frame_num < 0x800 {
            frame.push(0xC0 | ((frame_num >> 6) as u8));
            frame.push(0x80 | ((frame_num & 0x3F) as u8));
        } else {
            frame.push(0xE0 | ((frame_num >> 12) as u8));
            frame.push(0x80 | (((frame_num >> 6) & 0x3F) as u8));
            frame.push(0x80 | ((frame_num & 0x3F) as u8));
        }
        frame.extend_from_slice(&((n - 1) as u16).to_be_bytes());
        frame.push(crc8(&frame));
        for _ch in 0..2 {
            frame.push(0x02); // VERBATIM 16-bit
            for f in 0..n {
                let t = (pos + f) as f64 / sample_rate as f64;
                let s = ((2.0 * PI * 440.0 * t).sin() * 8_000.0).round() as i16;
                frame.extend_from_slice(&s.to_be_bytes());
            }
        }
        let c16 = crc16(&frame);
        frame.extend_from_slice(&c16.to_be_bytes());
        out.extend_from_slice(&frame);
        pos += n;
        frame_num += 1;
    }

    let mut file = File::create(path).expect("create temp stress FLAC");
    file.write_all(&out).expect("write temp stress FLAC");
}

#[test]
fn hot_switch_exclusive_shared_upsampling_and_seek_no_crash() {
    if !has_audio_render_device() {
        eprintln!("Skipping hardware test: no WASAPI render endpoint detected (headless CI)");
        return;
    }
    let _hw = HARDWARE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let flac = temp_flac("hot_switch_44k1.flac");
    write_stereo_flac_16(&flac, 44_100, 3);

    let mut cfg = AudioConfig::default();
    let engine = AudioEngine::new(cfg.clone());
    engine.play_track(TrackRequest::from_path(&flac)).unwrap();
    thread::sleep(Duration::from_millis(80));

    // Hot-switch output modes rapidly without crashing or deadlocking.
    cfg.output_mode = OutputMode::WasapiShared;
    cfg.shared_volume_linear = 0.25;
    engine.update_config(cfg.clone()).unwrap();
    thread::sleep(Duration::from_millis(50));

    cfg.output_mode = OutputMode::WasapiExclusive;
    engine.update_config(cfg.clone()).unwrap();
    thread::sleep(Duration::from_millis(50));

    // Hot-switch upsampling ratios.
    for mode in [
        UpsamplingMode::Integer2x,
        UpsamplingMode::FixedRate(192_000),
        UpsamplingMode::Off,
    ] {
        cfg.dsp.upsampling = mode;
        engine.update_config(cfg.clone()).unwrap();
        thread::sleep(Duration::from_millis(40));
    }

    // Toggle hard bypass and EQ.
    cfg.dsp.hard_bypass = true;
    engine.update_config(cfg.clone()).unwrap();
    thread::sleep(Duration::from_millis(30));

    cfg.dsp.hard_bypass = false;
    cfg.dsp.eq.enabled = true;
    cfg.dsp.eq.bands[2].gain_db = 3.0;
    engine.update_config(cfg).unwrap();
    thread::sleep(Duration::from_millis(30));

    // Seek mid-track, pause, resume, stop, clean drop.
    engine.seek(1200);
    thread::sleep(Duration::from_millis(50));
    engine.pause();
    thread::sleep(Duration::from_millis(30));
    engine.resume();
    thread::sleep(Duration::from_millis(30));
    engine.stop();
    let stop_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while engine.state() != PlaybackState::Stopped && std::time::Instant::now() < stop_deadline {
        thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(engine.state(), PlaybackState::Stopped);

    drop(engine);
    let _ = fs::remove_file(flac);
}

#[test]
fn unplugged_or_invalid_dac_recovers_cleanly() {
    let flac = temp_flac("dac_unplug.flac");
    write_stereo_flac_16(&flac, 44_100, 1);

    let cfg = AudioConfig {
        device_id: Some("INVALID-UNPLUGGED-USB-DAC-ID".to_owned()),
        ..AudioConfig::default()
    };
    let engine = AudioEngine::new(cfg.clone());
    let rx = engine.subscribe_events();

    engine.play_track(TrackRequest::from_path(&flac)).unwrap();

    // Must report error cleanly without panicking and remain stopped.
    let mut saw_error = false;
    for _ in 0..20 {
        if let Ok(evt) = rx.recv_timeout(Duration::from_millis(50))
            && matches!(evt, AudioEngineEvent::Error { .. })
        {
            saw_error = true;
            break;
        }
    }
    assert!(saw_error, "invalid/disconnected DAC must emit an error event");
    assert_eq!(engine.state(), PlaybackState::Stopped);

    // Recover by switching back to system default device (`None`).
    let mut recovered = cfg;
    recovered.device_id = None;
    engine.update_config(recovered).unwrap();
    assert!(!engine.is_playing());

    // Confirm DeviceMonitor starts and shuts down cleanly.
    let (tx, _rx) = crossbeam_channel::unbounded();
    let monitor = DeviceMonitor::start(tx);
    thread::sleep(Duration::from_millis(60));
    drop(monitor);
    drop(engine);

    let _ = fs::remove_file(flac);
}

#[test]
fn memory_stability_1000_dsp_ringbuf_fft_cycles() {
    let source = AudioFormat {
        codec: CodecKind::Flac,
        sample_rate: 44_100,
        channels: 2,
        bit_depth: 16,
        total_frames: None,
        bitrate_kbps: None,
        is_dop: false,
        is_native_dsd: false,
        dsd_rate: None,
    };
    let wire = StreamFormatDescriptor {
        sample_rate: 88_200,
        channels: 2,
        bits_per_sample: 32,
        valid_bits_per_sample: 24,
        is_float: false,
        is_dop: false,
        is_native_dsd: false,
    };
    let mut cfg = AudioConfig::default();
    cfg.dsp.upsampling = UpsamplingMode::Integer2x;
    cfg.dsp.dither = DitherMode::Tpdf;
    cfg.dsp.eq = EqConfig {
        enabled: true,
        preamp_db: -2.0,
        bands: vec![EqBand {
            enabled: true,
            filter_type: EqFilterType::Peaking,
            freq_hz: 1000.0,
            gain_db: 2.0,
            q: 1.41,
        }],
    };
    let req = TrackRequest::from_path("virtual.flac");
    let mut dsp = DspPipeline::new(&source, &req, &cfg, 88_200, wire, OutputMode::WasapiExclusive)
        .unwrap();

    let rb = HeapRb::<u8>::new(262_144);
    let (mut prod, mut cons) = rb.split();
    let mut fft = RealtimeFftAnalyzer::new(88_200);
    let mut bars = [0u8; FFT_BANDS];

    // Fixed 512-frame input block reused across all 1,000 cycles.
    let pcm_f64: Vec<f64> = (0..512 * 2)
        .map(|i| 0.4 * (2.0 * PI * 1000.0 * (i / 2) as f64 / 44_100.0).sin())
        .collect();
    let pcm_i32 = vec![0i32; 512 * 2];
    let mut wire_bytes = Vec::<u8>::with_capacity(32_768);
    let mut fft_mono = Vec::<f32>::with_capacity(4_096);
    let mut drain = vec![0u8; 32_768];

    // Warm up allocator once.
    dsp.process(&pcm_f64, &pcm_i32, &mut wire_bytes, &mut fft_mono).unwrap();
    let wire_cap_after_warmup = wire_bytes.capacity();
    let fft_cap_after_warmup = fft_mono.capacity();

    for _ in 0..1000 {
        let _ = dsp.process(&pcm_f64, &pcm_i32, &mut wire_bytes, &mut fft_mono).unwrap();
        if !wire_bytes.is_empty() {
            let _ = prod.push_slice(&wire_bytes);
            while cons.pop_slice(&mut drain) > 0 {}
        }
        if !fft_mono.is_empty() {
            fft.push_samples(&fft_mono);
            fft.compute_bands(&mut bars);
        }
    }

    assert!(
        wire_bytes.capacity() <= wire_cap_after_warmup * 2,
        "wire_bytes capacity grew unexpectedly: {} -> {}",
        wire_cap_after_warmup,
        wire_bytes.capacity()
    );
    assert!(
        fft_mono.capacity() <= fft_cap_after_warmup * 2,
        "fft_mono capacity grew unexpectedly: {} -> {}",
        fft_cap_after_warmup,
        fft_mono.capacity()
    );
    assert!(bars.iter().any(|&b| b > 0));
}

#[test]
fn position_ms_consistent_under_upsampling_and_seek() {
    if !has_audio_render_device() {
        eprintln!("Skipping hardware test: no WASAPI render endpoint detected (headless CI)");
        return;
    }
    let _hw = HARDWARE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let flac = temp_flac("pos_upsample.flac");
    write_stereo_flac_16(&flac, 44_100, 3);

    let mut cfg = AudioConfig {
        output_mode: OutputMode::WasapiShared,
        ..AudioConfig::default()
    };
    cfg.dsp.upsampling = UpsamplingMode::Integer2x;

    let engine = AudioEngine::new(cfg);
    let rx = engine.subscribe_events();
    engine.play_track(TrackRequest::from_path(&flac)).unwrap();

    // Wait deterministically until playback stream is open and running.
    let mut playing = false;
    for _ in 0..80 {
        if let Ok(evt) = rx.recv_timeout(Duration::from_millis(50))
            && matches!(evt, AudioEngineEvent::StateChanged { state: PlaybackState::Playing })
        {
            playing = true;
            break;
        }
    }
    assert!(playing, "engine should enter Playing state");

    engine.seek(1500);
    let mut pos = 0u64;
    for _ in 0..30 {
        thread::sleep(Duration::from_millis(20));
        pos = engine.position_ms();
        if pos >= 1400 {
            break;
        }
    }
    assert!(
        (1400..=2400).contains(&pos),
        "position_ms after seek(1500) under upsampling should be ~1500-1800ms, got {pos}ms"
    );

    engine.stop();
    drop(engine);
    let _ = fs::remove_file(flac);
}

#[test]
fn mid_track_switch_after_seek_resets_position_to_zero() {
    if !has_audio_render_device() {
        eprintln!("Skipping hardware test: no WASAPI render endpoint detected (headless CI)");
        return;
    }
    let _hw = HARDWARE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let track_a = temp_flac("switch_reset_a.flac");
    let track_b = temp_flac("switch_reset_b.flac");
    write_stereo_flac_16(&track_a, 44_100, 3);
    write_stereo_flac_16(&track_b, 48_000, 3);

    let cfg = AudioConfig {
        output_mode: OutputMode::WasapiShared,
        ..AudioConfig::default()
    };
    let engine = AudioEngine::new(cfg);
    let rx = engine.subscribe_events();

    engine.play_track(TrackRequest::from_path(&track_a)).unwrap();
    let mut playing = false;
    for _ in 0..80 {
        if let Ok(evt) = rx.recv_timeout(Duration::from_millis(50))
            && matches!(evt, AudioEngineEvent::StateChanged { state: PlaybackState::Playing })
        {
            playing = true;
            break;
        }
    }
    assert!(playing, "engine should enter Playing state for track A");

    engine.seek(1500);
    let mut pos_a = 0u64;
    for _ in 0..30 {
        thread::sleep(Duration::from_millis(20));
        pos_a = engine.position_ms();
        if pos_a >= 1400 {
            break;
        }
    }
    assert!(
        pos_a >= 1400,
        "expected track A position >= 1400ms after seek, got {pos_a}ms"
    );

    // Switch mid-song to track B; position must reset synchronously to 0 and stay near 0.
    engine.play_track(TrackRequest::from_path(&track_b)).unwrap();
    let immediate_pos = engine.position_ms();
    assert_eq!(
        immediate_pos, 0,
        "position_ms must reset synchronously to 0 when play_track is called, got {immediate_pos}ms"
    );

    let mut started_b = false;
    for _ in 0..80 {
        if let Ok(evt) = rx.recv_timeout(Duration::from_millis(50))
            && matches!(evt, AudioEngineEvent::TrackStarted { ref path, .. } if path == &track_b)
        {
            started_b = true;
            break;
        }
    }
    assert!(started_b, "track B should start");

    thread::sleep(Duration::from_millis(200));
    let pos_b = engine.position_ms();
    assert!(
        pos_b < 750,
        "track B position_ms must not inherit track A's seek offset, got {pos_b}ms"
    );

    engine.stop();
    drop(engine);
    let _ = fs::remove_file(track_a);
    let _ = fs::remove_file(track_b);
}

#[test]
fn resampler_fft_384khz_throughput_far_exceeds_realtime() {
    use std::time::Instant;
    use vesper_lib::audio::dsp::resampler::VesperResampler;
    use vesper_lib::audio::types::{FilterPhase, FilterRollOff};

    // Resample 2 seconds of 44.1 kHz stereo -> 384 kHz (worst-case non-integer ratio).
    let mut resampler = VesperResampler::new(
        44_100,
        384_000,
        2,
        FilterPhase::LinearPhase,
        FilterRollOff::Steep,
    )
    .unwrap();

    let input: Vec<f64> = (0..44_100 * 2 * 2)
        .map(|i| 0.5 * (2.0 * PI * 1000.0 * (i / 2) as f64 / 44_100.0).sin())
        .collect();
    let mut out = Vec::new();

    let start = Instant::now();
    let written = resampler.process_interleaved(&input, &mut out).unwrap();
    let elapsed = start.elapsed();

    println!(
        "FFT resample 44.1kHz->384kHz (2s stereo): produced {} frames in {:.1} ms ({:.1}x realtime)",
        written,
        elapsed.as_secs_f64() * 1000.0,
        2.0 / elapsed.as_secs_f64().max(1e-6)
    );
    assert!(written > 600_000);
    assert!(
        elapsed.as_secs_f64() < 0.1,
        "Linear-phase 384 kHz upsampling must exceed 20x realtime (<100ms); took {:.3}s",
        elapsed.as_secs_f64()
    );

    // Benchmark true polyphase Minimum-Phase 44.1 kHz -> 384 kHz (2s stereo).
    let mut min_resampler = VesperResampler::new(
        44_100,
        384_000,
        2,
        FilterPhase::MinimumPhase,
        FilterRollOff::Steep,
    )
    .unwrap();
    let mut min_out = Vec::new();
    let min_start = Instant::now();
    let min_written = min_resampler
        .process_interleaved(&input, &mut min_out)
        .unwrap();
    let min_elapsed = min_start.elapsed();
    let min_rt = 2.0 / min_elapsed.as_secs_f64().max(1e-6);

    println!(
        "Polyphase Min-Phase 44.1kHz->384kHz (2s stereo): produced {} frames in {:.1} ms ({:.1}x realtime)",
        min_written,
        min_elapsed.as_secs_f64() * 1000.0,
        min_rt
    );
    assert!(min_written > 600_000);
    assert!(
        min_rt > 10.0,
        "Minimum-phase 384 kHz upsampling must exceed 10x realtime; got {:.1}x ({:.1} ms)",
        min_rt,
        min_elapsed.as_secs_f64() * 1000.0
    );
}
