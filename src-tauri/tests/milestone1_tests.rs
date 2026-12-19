//! Milestone 1 (`v0.2.0`) verification tests:
//! - ASIO vtable slot layout & safe registry enumeration
//! - WASAPI 705.6 / 768 kHz probe list & safe probing
//! - Memory Play RAM preloading within budget & streaming fallback
//! - 64-bit float dithered volume ramp smoothing & SignalPath transitions
//! - Headroom ISP protection & lock-free clip counter / reset
//! - External Open With / drag-and-drop extension filtering

use std::path::Path;
use std::sync::atomic::Ordering;

use vesper_lib::audio::decoder::AudioSourceDecoder;
use vesper_lib::audio::dsp::{DspLiveHandles, DspPipeline};
use vesper_lib::audio::memory_play::{try_preload_track, MemoryPreloadResult};
use vesper_lib::audio::output::asio_out::{asio_vtable_slot_count, list_asio_drivers};
use vesper_lib::audio::output::wasapi_out::STANDARD_PROBE_RATES;
use vesper_lib::audio::signal_path::{SignalPath, SignalQuality};
use vesper_lib::audio::types::{
    AudioConfig, AudioError, AudioFormat, CodecKind, OutputMode, StreamFormatDescriptor,
    TrackRequest, VolumeMode,
};
use vesper_lib::platform::open_paths::{is_supported_audio_path, partition_external_paths};

struct SyntheticPcmDecoder {
    fmt: AudioFormat,
    total_frames: usize,
    cursor: usize,
}

impl SyntheticPcmDecoder {
    fn new(sample_rate: u32, channels: u16, total_frames: usize) -> Self {
        Self {
            fmt: AudioFormat {
                codec: CodecKind::Flac,
                sample_rate,
                channels,
                bit_depth: 24,
                total_frames: Some(total_frames as u64),
                bitrate_kbps: Some(2304),
                is_dop: false,
                is_native_dsd: false,
                dsd_rate: None,
            },
            total_frames,
            cursor: 0,
        }
    }
}

impl AudioSourceDecoder for SyntheticPcmDecoder {
    fn format(&self) -> &AudioFormat {
        &self.fmt
    }

    fn decode_next(
        &mut self,
        out_f64: &mut Vec<f64>,
        out_i32: &mut Vec<i32>,
    ) -> Result<usize, AudioError> {
        out_f64.clear();
        out_i32.clear();
        if self.cursor >= self.total_frames {
            return Ok(0);
        }
        let take = (self.total_frames - self.cursor).min(512);
        let ch = self.fmt.channels as usize;
        for i in 0..take {
            let t = (self.cursor + i) as f64 / self.fmt.sample_rate as f64;
            let s = (2.0 * std::f64::consts::PI * 1000.0 * t).sin() * 0.5;
            let s_i = (s * 8_388_607.0).round() as i32;
            for _ in 0..ch {
                out_f64.push(s);
                out_i32.push(s_i);
            }
        }
        self.cursor += take;
        Ok(take)
    }

    fn seek(&mut self, frame: u64) -> Result<u64, AudioError> {
        let clamped = (frame as usize).min(self.total_frames);
        self.cursor = clamped;
        Ok(clamped as u64)
    }
}

#[test]
fn asio_vtable_and_enumeration_smoke() {
    // 3 IUnknown slots + 21 IASIO slots = 24 function pointers on Win64.
    assert_eq!(asio_vtable_slot_count(), 24);
    // Must succeed cleanly with zero panics even on machines without ASIO drivers.
    let _drivers = list_asio_drivers();
}

#[test]
fn wasapi_probe_rates_include_705_6_and_768_khz() {
    assert!(STANDARD_PROBE_RATES.contains(&705_600));
    assert!(STANDARD_PROBE_RATES.contains(&768_000));
}

#[test]
fn memory_play_preload_seek_and_budget_fallback() {
    // Small track fits easily in a 1 MiB budget.
    let mut small = SyntheticPcmDecoder::new(48_000, 2, 4_096);
    match try_preload_track(&mut small, 1024 * 1024).expect("preload should succeed") {
        MemoryPreloadResult::Cached { mut decoder, bytes_used } => {
            assert!(bytes_used > 0);
            let mut f64_buf = Vec::new();
            let mut i32_buf = Vec::new();
            let n1 = decoder.decode_next(&mut f64_buf, &mut i32_buf).unwrap();
            assert_eq!(n1, 1024);
            let landed = decoder.seek(2048).unwrap();
            assert_eq!(landed, 2048);
            let n2 = decoder.decode_next(&mut f64_buf, &mut i32_buf).unwrap();
            assert_eq!(n2, 1024);
        }
        MemoryPreloadResult::SkippedOverBudget { .. } => {
            panic!("small track should fit inside 1 MiB budget");
        }
    }

    // Track exceeding budget must gracefully fall back without consuming streaming decoder.
    let mut big = SyntheticPcmDecoder::new(48_000, 2, 4_096);
    match try_preload_track(&mut big, 1024).expect("fallback should succeed") {
        MemoryPreloadResult::Cached { .. } => panic!("should exceed tiny 1 KiB budget"),
        MemoryPreloadResult::SkippedOverBudget { estimated_bytes } => {
            assert!(estimated_bytes > 1024);
        }
    }
}

#[test]
fn volume_64bit_signal_path_transitions_and_ram_cached_node() {
    let source = AudioFormat {
        codec: CodecKind::Flac,
        sample_rate: 96_000,
        channels: 2,
        bit_depth: 24,
        total_frames: Some(96_000 * 60),
        bitrate_kbps: Some(2900),
        is_dop: false,
        is_native_dsd: false,
        dsd_rate: None,
    };
    let wire = StreamFormatDescriptor {
        sample_rate: 96_000,
        channels: 2,
        bits_per_sample: 32,
        valid_bits_per_sample: 24,
        is_float: false,
        is_dop: false,
        is_native_dsd: false,
    };

    // Fixed full-scale with RAM cache -> BitPerfect + RAM Cached node.
    let mut cfg = AudioConfig {
        volume_mode: VolumeMode::FixedFullScale,
        ..AudioConfig::default()
    };
    let sp_bp = SignalPath::build_with_memory(
        &source,
        &cfg,
        96_000,
        wire,
        "Test DAC",
        OutputMode::WasapiExclusive,
        true,
        Some(32 * 1024 * 1024),
    );
    assert_eq!(sp_bp.classification, SignalQuality::BitPerfect);
    assert!(sp_bp.ram_cached);
    assert!(sp_bp.nodes.iter().any(|n| n.label == "RAM Cached"));

    // Hardware Endpoint Volume -> stays BitPerfect.
    cfg.volume_mode = VolumeMode::HardwareEndpoint;
    cfg.exclusive_volume_linear = 0.5;
    let sp_hw = SignalPath::build_with_memory(
        &source,
        &cfg,
        96_000,
        wire,
        "Test DAC",
        OutputMode::WasapiExclusive,
        true,
        None,
    );
    assert_eq!(sp_hw.classification, SignalQuality::BitPerfect);
    assert!(sp_hw.classification_detail.is_none());

    // 64-bit Float Dithered Software Volume < 0 dB -> Enhanced (64-bit Volume).
    cfg.volume_mode = VolumeMode::Software64BitDithered;
    cfg.exclusive_volume_linear = 0.5;
    let sp_sw = SignalPath::build_with_memory(
        &source,
        &cfg,
        96_000,
        wire,
        "Test DAC",
        OutputMode::WasapiExclusive,
        false,
        None,
    );
    assert_eq!(sp_sw.classification, SignalQuality::Enhanced);
    assert_eq!(sp_sw.classification_detail.as_deref(), Some("64-bit Volume"));
}

#[test]
fn headroom_prevents_clipping_and_clip_counter_tracks() {
    let source = AudioFormat {
        codec: CodecKind::Wav,
        sample_rate: 48_000,
        channels: 2,
        bit_depth: 24,
        total_frames: Some(512),
        bitrate_kbps: None,
        is_dop: false,
        is_native_dsd: false,
        dsd_rate: None,
    };
    let wire = StreamFormatDescriptor {
        sample_rate: 48_000,
        channels: 2,
        bits_per_sample: 32,
        valid_bits_per_sample: 24,
        is_float: false,
        is_dop: false,
        is_native_dsd: false,
    };
    let req = TrackRequest::from_path("hot.wav");
    // Hot signal (+1.58 dBFS -> linear ~1.20)
    let hot_f64 = vec![1.2_f64; 512 * 2];
    let hot_i32 = vec![8_388_607_i32; 512 * 2];
    let mut wire_bytes = Vec::new();
    let mut fft_mono = Vec::new();

    // Without headroom (EQ preamp 0 dB forces DSP active) -> clips detected.
    let mut cfg_clip = AudioConfig::default();
    cfg_clip.dsp.eq.enabled = true;
    cfg_clip.dsp.eq.preamp_db = 0.5;
    cfg_clip.dsp.headroom_db = 0.0;
    let live_clip = DspLiveHandles::default();
    let mut dsp_clip = DspPipeline::with_live_handles(
        &source,
        &req,
        &cfg_clip,
        48_000,
        wire,
        OutputMode::WasapiExclusive,
        live_clip.clone(),
    )
    .unwrap();
    dsp_clip
        .process(&hot_f64, &hot_i32, &mut wire_bytes, &mut fft_mono)
        .unwrap();
    assert!(live_clip.clip_count.load(Ordering::Relaxed) > 0);
    assert!(f32::from_bits(live_clip.peak_dbfs_bits.load(Ordering::Relaxed)) > 0.0);

    // With -3.0 dB headroom on 1.20 signal (~0.85 linear < 1.0) -> zero clips.
    let mut cfg_safe = AudioConfig::default();
    cfg_safe.dsp.eq.enabled = true;
    cfg_safe.dsp.eq.preamp_db = 0.0;
    cfg_safe.dsp.headroom_db = -3.0;
    let live_safe = DspLiveHandles::default();
    let mut dsp_safe = DspPipeline::with_live_handles(
        &source,
        &req,
        &cfg_safe,
        48_000,
        wire,
        OutputMode::WasapiExclusive,
        live_safe.clone(),
    )
    .unwrap();
    dsp_safe
        .process(&hot_f64, &hot_i32, &mut wire_bytes, &mut fft_mono)
        .unwrap();
    assert_eq!(live_safe.clip_count.load(Ordering::Relaxed), 0);
}

#[test]
fn external_open_paths_filters_supported_extensions() {
    assert!(is_supported_audio_path(Path::new("song.FLAC")));
    assert!(is_supported_audio_path(Path::new("album.iso")));
    assert!(is_supported_audio_path(Path::new("master.wv")));
    assert!(is_supported_audio_path(Path::new("track.dsf")));
    assert!(!is_supported_audio_path(Path::new("notes.txt")));
    assert!(!is_supported_audio_path(Path::new("image.png")));

    let (files, dirs) = partition_external_paths(&["nonexistent_file.flac".to_owned()]);
    assert!(files.is_empty());
    assert!(dirs.is_empty());
}
