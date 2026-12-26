//! Multi-format audio scanning, probing, decoding, seeking, DSP channel remapping,
//! and end-to-end compatibility tests (deterministic pure-Rust + real `ffmpeg` fixtures).

use std::f64::consts::PI;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use hound::{SampleFormat, WavSpec, WavWriter};
use symphonia::core::codecs::audio::well_known::{
    CODEC_ID_AAC, CODEC_ID_ALAC, CODEC_ID_FLAC, CODEC_ID_MP2, CODEC_ID_MP3, CODEC_ID_OPUS,
    CODEC_ID_PCM_S16LE, CODEC_ID_VORBIS,
};
use symphonia::core::formats::well_known::{FORMAT_ID_AIFF, FORMAT_ID_MKV, FORMAT_ID_OGG, FORMAT_ID_WAVE};
use vesper_lib::audio::analysis::compute_offline_spectrogram;
use vesper_lib::audio::decoder::open_decoder;
use vesper_lib::audio::decoder::symphonia_dec::{detect_codec, normalize_opus_extra_data};
use vesper_lib::audio::dsp::{remix_channels_f64, DspPipeline};
use vesper_lib::audio::memory_play::{try_preload_track, MemoryPreloadResult};
use vesper_lib::audio::types::{
    AudioConfig, AudioFormat, CodecKind, DsdMode, OutputMode, StreamFormatDescriptor, TrackRequest,
};
use vesper_lib::library::analysis_worker::analyze_track_loudness_and_dr;
use vesper_lib::library::db::{LibraryDb, NewTrack};
use vesper_lib::library::scanner::{inspect_audio_file, is_indexable_audio_path, scan_folders};
use vesper_lib::platform::open_paths::is_supported_audio_path;

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "vesper_multiformat_{}_{}_{}",
        std::process::id(),
        id,
        tag
    ));
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Computes Ogg CRC-32 (direct non-reflected polynomial `0x04C11DB7`, init 0, xorout 0).
fn ogg_crc32(data: &[u8]) -> u32 {
    let mut crc = 0_u32;
    for &b in data {
        crc ^= (b as u32) << 24;
        for _ in 0..8 {
            if (crc & 0x8000_0000) != 0 {
                crc = (crc << 1) ^ 0x04C1_1DB7;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

fn push_ogg_page(out: &mut Vec<u8>, serial: u32, seq: u32, header_type: u8, absgp: u64, packets: &[&[u8]]) {
    let mut lacing = Vec::new();
    let mut body = Vec::new();
    for pkt in packets {
        let mut rem = pkt.len();
        while rem >= 255 {
            lacing.push(255_u8);
            rem -= 255;
        }
        lacing.push(rem as u8);
        body.extend_from_slice(pkt);
    }

    let page_start = out.len();
    out.extend_from_slice(b"OggS");
    out.push(0); // version
    out.push(header_type);
    out.extend_from_slice(&absgp.to_le_bytes());
    out.extend_from_slice(&serial.to_le_bytes());
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes()); // CRC placeholder
    out.push(lacing.len() as u8);
    out.extend_from_slice(&lacing);
    out.extend_from_slice(&body);

    let crc = ogg_crc32(&out[page_start..]);
    out[page_start + 22..page_start + 26].copy_from_slice(&crc.to_le_bytes());
}

fn build_ogg_opus_bytes(packets: &[&[u8]], title: &str, artist: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let serial = 0x5645_5350_u32;

    // Page 0 (BOS): RFC 7845 OpusHead (version 1, 2 ch, pre_skip 312, 44100 input rate, gain 0, family 0).
    let mut opus_head = Vec::with_capacity(19);
    opus_head.extend_from_slice(b"OpusHead");
    opus_head.push(1); // version
    opus_head.push(2); // channels
    opus_head.extend_from_slice(&312_u16.to_le_bytes());
    opus_head.extend_from_slice(&44_100_u32.to_le_bytes()); // intentionally non-48k input rate
    opus_head.extend_from_slice(&0_i16.to_le_bytes());
    opus_head.push(0); // mapping family 0
    push_ogg_page(&mut out, serial, 0, 0x02, 0, &[&opus_head]);

    // Page 1: OpusTags
    let vendor = b"vesper-test";
    let t_tag = format!("TITLE={title}");
    let a_tag = format!("ARTIST={artist}");
    let mut opus_tags = Vec::new();
    opus_tags.extend_from_slice(b"OpusTags");
    opus_tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    opus_tags.extend_from_slice(vendor);
    opus_tags.extend_from_slice(&2_u32.to_le_bytes());
    opus_tags.extend_from_slice(&(t_tag.len() as u32).to_le_bytes());
    opus_tags.extend_from_slice(t_tag.as_bytes());
    opus_tags.extend_from_slice(&(a_tag.len() as u32).to_le_bytes());
    opus_tags.extend_from_slice(a_tag.as_bytes());
    push_ogg_page(&mut out, serial, 1, 0x00, 0, &[&opus_tags]);

    // Page 2 (EOS): Opus packets (each 20 ms = 960 samples @ 48 kHz)
    let total_samples = (packets.len() as u64) * 960;
    push_ogg_page(&mut out, serial, 2, 0x04, total_samples, packets);
    out
}

#[test]
fn opus_head_dops_normalization_swaps_be_to_le_for_v0_only() {
    // Version 0 (ISO/MP4 dOps): big-endian pre_skip=312 (0x0138), input_rate=44100 (0x0000AC44), gain=-256 (0xFF00).
    let mut dops = [
        b'O', b'p', b'u', b's', b'H', b'e', b'a', b'd',
        0,    // version 0
        2,    // channels
        0x01, 0x38, // pre_skip BE = 312
        0x00, 0x00, 0xAC, 0x44, // input_rate BE = 44100
        0xFF, 0x00, // output_gain BE = -256
        0,    // mapping family 0
    ];
    normalize_opus_extra_data(&mut dops);
    assert_eq!(u16::from_le_bytes([dops[10], dops[11]]), 312);
    assert_eq!(u32::from_le_bytes([dops[12], dops[13], dops[14], dops[15]]), 44_100);
    assert_eq!(i16::from_le_bytes([dops[16], dops[17]]), -256);

    // Version 1 (Ogg/MKV): already little-endian — must stay untouched.
    let mut ogg = [
        b'O', b'p', b'u', b's', b'H', b'e', b'a', b'd',
        1,    // version 1
        2,    // channels
        0x38, 0x01, // pre_skip LE = 312
        0x80, 0xBB, 0x00, 0x00, // input_rate LE = 48000
        0x00, 0x01, // output_gain LE = +256
        0,    // mapping family 0
    ];
    let expected = ogg;
    normalize_opus_extra_data(&mut ogg);
    assert_eq!(ogg, expected);
}

#[test]
fn detect_codec_uses_well_known_constants() {
    assert_eq!(detect_codec(CODEC_ID_FLAC, FORMAT_ID_OGG, Path::new("a.flac")), CodecKind::Flac);
    assert_eq!(detect_codec(CODEC_ID_ALAC, FORMAT_ID_MKV, Path::new("a.m4a")), CodecKind::Alac);
    assert_eq!(detect_codec(CODEC_ID_AAC, FORMAT_ID_MKV, Path::new("a.m4a")), CodecKind::Aac);
    assert_eq!(detect_codec(CODEC_ID_MP3, FORMAT_ID_MKV, Path::new("a.mp3")), CodecKind::Mp3);
    assert_eq!(detect_codec(CODEC_ID_MP2, FORMAT_ID_MKV, Path::new("a.mp2")), CodecKind::Mp3);
    assert_eq!(detect_codec(CODEC_ID_VORBIS, FORMAT_ID_OGG, Path::new("a.ogg")), CodecKind::Vorbis);
    assert_eq!(detect_codec(CODEC_ID_OPUS, FORMAT_ID_OGG, Path::new("a.ogg")), CodecKind::Opus);
    assert_eq!(detect_codec(CODEC_ID_OPUS, FORMAT_ID_MKV, Path::new("a.webm")), CodecKind::Opus);
    assert_eq!(detect_codec(CODEC_ID_PCM_S16LE, FORMAT_ID_WAVE, Path::new("a.bin")), CodecKind::Wav);
    assert_eq!(detect_codec(CODEC_ID_PCM_S16LE, FORMAT_ID_AIFF, Path::new("a.bin")), CodecKind::Aiff);
}

#[test]
fn remix_channels_handles_mono_stereo_and_multichannel() {
    let mut out = Vec::new();

    // 1ch -> 2ch (dual mono)
    remix_channels_f64(&[0.5, -0.25], 1, 2, &mut out);
    assert_eq!(out, vec![0.5, 0.5, -0.25, -0.25]);

    // 2ch -> 6ch (FL/FR preserved, C/LFE/Ls/Rs zeroed)
    remix_channels_f64(&[0.4, -0.6], 2, 6, &mut out);
    assert_eq!(out, vec![0.4, -0.6, 0.0, 0.0, 0.0, 0.0]);

    // 6ch -> 2ch (ITU-R BS.775 downmix)
    remix_channels_f64(&[0.5, 0.2, 0.3, 1.0, 0.1, 0.4], 6, 2, &mut out);
    assert_eq!(out.len(), 2);
    assert!(out[0].is_finite() && out[1].is_finite());
    assert!(out[0].abs() <= 1.0 && out[1].abs() <= 1.0);

    // 2ch -> 2ch passthrough
    remix_channels_f64(&[0.1, -0.2, 0.3, -0.4], 2, 2, &mut out);
    assert_eq!(out, vec![0.1, -0.2, 0.3, -0.4]);
}

#[test]
fn dsp_pipeline_remixes_mono_to_stereo_and_51_to_stereo() {
    let cfg = AudioConfig::default();
    let wire_stereo = StreamFormatDescriptor {
        sample_rate: 48_000,
        channels: 2,
        bits_per_sample: 32,
        valid_bits_per_sample: 32,
        is_float: true,
        is_dop: false,
        is_native_dsd: false,
    };

    // Mono source -> stereo Exclusive must deactivate bypass and double sample count.
    let mono_src = AudioFormat {
        codec: CodecKind::Opus,
        sample_rate: 48_000,
        channels: 1,
        bit_depth: 16,
        total_frames: Some(4),
        bitrate_kbps: Some(96),
        is_dop: false,
        is_native_dsd: false,
        dsd_rate: None,
    };
    let mut mono_dsp = DspPipeline::new(
        &mono_src,
        &TrackRequest::from_path("mono.opus"),
        &cfg,
        48_000,
        wire_stereo,
        OutputMode::WasapiExclusive,
    )
    .expect("mono dsp");
    assert!(!mono_dsp.is_bypass_active(), "channel mismatch must disable bypass");
    let mut wire = Vec::new();
    let mut fft = Vec::new();
    let frames = mono_dsp
        .process(&[0.25, -0.5, 0.1, 0.0], &[8192, -16384, 3276, 0], &mut wire, &mut fft)
        .expect("mono process");
    assert_eq!(frames, 4);
    assert_eq!(wire.len(), 4 * 2 * 4);
    let l0 = f32::from_le_bytes([wire[0], wire[1], wire[2], wire[3]]);
    let r0 = f32::from_le_bytes([wire[4], wire[5], wire[6], wire[7]]);
    assert!((l0 - 0.25).abs() < 1e-5 && (r0 - 0.25).abs() < 1e-5);

    // 5.1 source -> stereo Shared must downmix cleanly.
    let ch6_src = AudioFormat {
        channels: 6,
        ..mono_src
    };
    let mut ch6_dsp = DspPipeline::new(
        &ch6_src,
        &TrackRequest::from_path("surround.flac"),
        &cfg,
        48_000,
        wire_stereo,
        OutputMode::WasapiShared,
    )
    .expect("5.1 dsp");
    let f64_in = vec![0.3, -0.3, 0.2, 0.9, 0.1, -0.1, 0.4, 0.4, 0.0, 0.5, -0.2, 0.2];
    let i32_in = vec![0; f64_in.len()];
    let out_frames = ch6_dsp
        .process(&f64_in, &i32_in, &mut wire, &mut fft)
        .expect("5.1 process");
    assert_eq!(out_frames, 2);
    assert_eq!(wire.len(), 2 * 2 * 4);
}

#[test]
fn minimal_ogg_opus_scan_decode_and_seek() {
    let dir = temp_dir("ogg_opus");
    let covers = dir.join("covers");
    let path = dir.join("synthetic.opus");

    // 50 valid 20 ms Fullband stereo CELT silence frames (1.0 s total).
    let silence_pkt = [0xFC_u8, 0xFF, 0xFE];
    let packets: Vec<&[u8]> = vec![&silence_pkt; 50];
    let bytes = build_ogg_opus_bytes(&packets, "Opus Test", "Vesper");
    fs::write(&path, bytes).expect("write synthetic opus");

    let track = inspect_audio_file(&path, &covers, None);
    assert_eq!(track.codec, "OPUS");
    assert_eq!(track.sample_rate, 48_000, "Opus must report 48 kHz playback rate, not input_sample_rate");
    assert!(track.duration_ms >= 900, "expected ~1000 ms, got {}", track.duration_ms);
    assert_eq!(track.title, "Opus Test");
    assert_eq!(track.artist, "Vesper");

    let mut dec = open_decoder(&TrackRequest::from_path(&path), DsdMode::Pcm).expect("open opus");
    assert_eq!(dec.format().codec, CodecKind::Opus);
    assert_eq!(dec.format().sample_rate, 48_000);
    assert_eq!(dec.format().channels, 2);

    let (mut f64_buf, mut i32_buf) = (Vec::new(), Vec::new());
    let mut total_frames = 0usize;
    loop {
        let n = dec.decode_next(&mut f64_buf, &mut i32_buf).expect("decode opus");
        if n == 0 {
            break;
        }
        assert_eq!(f64_buf.len(), n * 2);
        assert_eq!(i32_buf.len(), n * 2);
        total_frames += n;
    }
    assert!(total_frames >= 40_000, "expected ~48000 frames, got {total_frames}");

    let landed = dec.seek(24_000).expect("seek opus");
    assert!(landed <= 26_000);
    let n_after = dec.decode_next(&mut f64_buf, &mut i32_buf).expect("decode after seek");
    assert!(n_after > 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn misnamed_wav_as_opus_sniffs_and_decodes() {
    let dir = temp_dir("misnamed");
    let covers = dir.join("covers");
    let path = dir.join("actually_wav.opus");

    let spec = WavSpec {
        channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(&path, spec).expect("create wav");
    for i in 0..48_000 {
        let s = ((2.0 * PI * 440.0 * i as f64 / 48_000.0).sin() * 16_000.0) as i16;
        writer.write_sample(s).expect("sample L");
        writer.write_sample(s).expect("sample R");
    }
    writer.finalize().expect("finalize wav");

    let meta = inspect_audio_file(&path, &covers, None);
    assert_eq!(meta.codec, "WAV", "content sniffing should detect actual WAV codec");
    assert_eq!(meta.sample_rate, 48_000);
    assert!(meta.duration_ms >= 950);

    let mut dec = open_decoder(&TrackRequest::from_path(&path), DsdMode::Pcm).expect("open misnamed");
    assert_eq!(dec.format().codec, CodecKind::Wav);
    let (mut f64_buf, mut i32_buf) = (Vec::new(), Vec::new());
    let n = dec.decode_next(&mut f64_buf, &mut i32_buf).expect("decode misnamed");
    assert!(n > 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_ogg_opus_packets_return_error_not_silent_eof() {
    let dir = temp_dir("corrupt_opus");
    let path = dir.join("corrupt.opus");
    // Malformed Code-3 packet (TOC 0xFF with truncated frame-count byte) triggers DecodeError.
    let bad_pkt = [0xFF_u8];
    let packets: Vec<&[u8]> = vec![&bad_pkt; 4];
    let bytes = build_ogg_opus_bytes(&packets, "Bad", "Tester");
    fs::write(&path, bytes).expect("write corrupt opus");

    let mut dec = open_decoder(&TrackRequest::from_path(&path), DsdMode::Pcm).expect("open corrupt");
    let (mut f64_buf, mut i32_buf) = (Vec::new(), Vec::new());
    let res = dec.decode_next(&mut f64_buf, &mut i32_buf);
    assert!(res.is_err(), "undecodable stream must return Err, not silent Ok(0)");

    let _ = fs::remove_dir_all(&dir);
}

fn find_ffmpeg() -> Option<PathBuf> {
    let out = Command::new("ffmpeg").arg("-version").output().ok()?;
    if out.status.success() {
        Some(PathBuf::from("ffmpeg"))
    } else {
        None
    }
}

fn run_ffmpeg(ffmpeg: &Path, args: &[&str]) {
    let output = Command::new(ffmpeg)
        .arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .args(args)
        .output()
        .expect("spawn ffmpeg");
    assert!(
        output.status.success(),
        "ffmpeg {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

struct FixtureSpec<'a> {
    filename: &'a str,
    expected_codec: &'a str,
    expected_channels: u16,
    check_tags: bool,
    check_seek: bool,
    args: Vec<&'a str>,
}

#[test]
fn ffmpeg_multiformat_end_to_end() {
    let Some(ffmpeg) = find_ffmpeg() else {
        println!("Skipping ffmpeg_multiformat_end_to_end: ffmpeg not found on PATH");
        return;
    };

    let dir = temp_dir("ffmpeg_e2e");
    let covers = dir.join("covers");
    let src_wav = dir.join("src_stereo_48k.wav");
    let src_mono_wav = dir.join("src_mono_48k.wav");
    let cover_png = dir.join("cover.jpg");

    let src_str = src_wav.to_string_lossy().into_owned();
    let src_mono_str = src_mono_wav.to_string_lossy().into_owned();
    let cover_str = cover_png.to_string_lossy().into_owned();

    // Generate clean 1.5s 440 Hz stereo & mono WAV sources + tiny JPEG cover art via ffmpeg.
    run_ffmpeg(
        &ffmpeg,
        &[
            "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=1.5",
            "-ac", "2", "-c:a", "pcm_s24le", &src_str,
        ],
    );
    run_ffmpeg(
        &ffmpeg,
        &[
            "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=1.5",
            "-ac", "1", "-c:a", "pcm_s16le", &src_mono_str,
        ],
    );
    run_ffmpeg(
        &ffmpeg,
        &[
            "-f", "lavfi", "-i", "color=c=blue:s=64x64:d=1",
            "-frames:v", "1", &cover_str,
        ],
    );

    let out_path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let p_stereo_opus = out_path("stereo.opus");
    let p_cover_opus = out_path("cover.opus");
    let p_mono_opus = out_path("mono.opus");
    let p_opus_ogg = out_path("opus_in_ogg.ogg");
    let p_opus_webm = out_path("opus_in_webm.webm");
    let p_webm_named_opus = out_path("webm_named_opus.opus");
    let p_opus_mka = out_path("opus_in_mka.mka");
    let p_opus_m4a = out_path("opus_in_m4a.m4a");
    let p_aac_m4a = out_path("aac_in_m4a.m4a");
    let p_alac_m4a = out_path("alac_in_m4a.m4a");
    let p_adts_aac = out_path("raw_adts.aac");
    let p_vorbis_ogg = out_path("vorbis.ogg");
    let p_stereo_mp3 = out_path("stereo.mp3");
    let p_mono_mp3 = out_path("mono.mp3");
    let p_pcm24_wav = out_path("pcm24.wav");
    let p_pcm32f_wav = out_path("pcm32f.wav");
    let p_pcm16_aiff = out_path("pcm16.aiff");
    let p_surround_flac = out_path("surround51.flac");

    let fixtures = vec![
        FixtureSpec {
            filename: "stereo.opus",
            expected_codec: "OPUS",
            expected_channels: 2,
            check_tags: true,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "libopus", "-b:a", "128k", "-metadata", "title=Test Track", "-metadata", "artist=Vesper Artist", &p_stereo_opus],
        },
        FixtureSpec {
            filename: "cover.opus",
            expected_codec: "OPUS",
            expected_channels: 2,
            check_tags: true,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "libopus", "-b:a", "128k", "-metadata", "title=Test Track", "-metadata", "artist=Vesper Artist", &p_cover_opus],
        },
        FixtureSpec {
            filename: "mono.opus",
            expected_codec: "OPUS",
            expected_channels: 1,
            check_tags: false,
            check_seek: true,
            args: vec!["-i", &src_mono_str, "-c:a", "libopus", "-b:a", "64k", &p_mono_opus],
        },
        FixtureSpec {
            filename: "opus_in_ogg.ogg",
            expected_codec: "OPUS",
            expected_channels: 2,
            check_tags: true,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "libopus", "-b:a", "128k", "-metadata", "title=Test Track", "-metadata", "artist=Vesper Artist", &p_opus_ogg],
        },
        FixtureSpec {
            filename: "opus_in_webm.webm",
            expected_codec: "OPUS",
            expected_channels: 2,
            check_tags: false,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "libopus", "-b:a", "128k", &p_opus_webm],
        },
        FixtureSpec {
            filename: "webm_named_opus.opus",
            expected_codec: "OPUS",
            expected_channels: 2,
            check_tags: false,
            check_seek: true,
            args: vec!["-i", &src_str, "-f", "webm", "-c:a", "libopus", "-b:a", "128k", &p_webm_named_opus],
        },
        FixtureSpec {
            filename: "opus_in_mka.mka",
            expected_codec: "OPUS",
            expected_channels: 2,
            check_tags: false,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "libopus", "-b:a", "128k", "-metadata", "title=Test Track", "-metadata", "artist=Vesper Artist", &p_opus_mka],
        },
        FixtureSpec {
            filename: "opus_in_m4a.m4a",
            expected_codec: "OPUS",
            expected_channels: 2,
            check_tags: true,
            check_seek: true,
            args: vec!["-i", &src_str, "-f", "mp4", "-c:a", "libopus", "-b:a", "128k", "-metadata", "title=Test Track", "-metadata", "artist=Vesper Artist", &p_opus_m4a],
        },
        FixtureSpec {
            filename: "aac_in_m4a.m4a",
            expected_codec: "AAC",
            expected_channels: 2,
            check_tags: true,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "aac", "-b:a", "192k", "-metadata", "title=Test Track", "-metadata", "artist=Vesper Artist", &p_aac_m4a],
        },
        FixtureSpec {
            filename: "alac_in_m4a.m4a",
            expected_codec: "ALAC",
            expected_channels: 2,
            check_tags: true,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "alac", "-metadata", "title=Test Track", "-metadata", "artist=Vesper Artist", &p_alac_m4a],
        },
        FixtureSpec {
            filename: "raw_adts.aac",
            expected_codec: "AAC",
            expected_channels: 2,
            check_tags: false,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "aac", "-b:a", "192k", "-f", "adts", &p_adts_aac],
        },
        FixtureSpec {
            filename: "vorbis.ogg",
            expected_codec: "OGG",
            expected_channels: 2,
            check_tags: true,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "libvorbis", "-q:a", "6", "-metadata", "title=Test Track", "-metadata", "artist=Vesper Artist", &p_vorbis_ogg],
        },
        FixtureSpec {
            filename: "stereo.mp3",
            expected_codec: "MP3",
            expected_channels: 2,
            check_tags: true,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "libmp3lame", "-b:a", "192k", "-metadata", "title=Test Track", "-metadata", "artist=Vesper Artist", &p_stereo_mp3],
        },
        FixtureSpec {
            filename: "mono.mp3",
            expected_codec: "MP3",
            expected_channels: 1,
            check_tags: false,
            check_seek: true,
            args: vec!["-i", &src_mono_str, "-c:a", "libmp3lame", "-b:a", "128k", &p_mono_mp3],
        },
        FixtureSpec {
            filename: "pcm24.wav",
            expected_codec: "WAV",
            expected_channels: 2,
            check_tags: false,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "pcm_s24le", &p_pcm24_wav],
        },
        FixtureSpec {
            filename: "pcm32f.wav",
            expected_codec: "WAV",
            expected_channels: 2,
            check_tags: false,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "pcm_f32le", &p_pcm32f_wav],
        },
        FixtureSpec {
            filename: "pcm16.aiff",
            expected_codec: "AIFF",
            expected_channels: 2,
            check_tags: false,
            check_seek: true,
            args: vec!["-i", &src_str, "-c:a", "pcm_s16be", &p_pcm16_aiff],
        },
        FixtureSpec {
            filename: "surround51.flac",
            expected_codec: "FLAC",
            expected_channels: 6,
            check_tags: false,
            check_seek: true,
            args: vec!["-i", &src_str, "-af", "pan=5.1|FL=c0|FR=c1|FC=0.5*c0+0.5*c1|LFE=0.2*c0|BL=c0|BR=c1", "-c:a", "flac", &p_surround_flac],
        },
    ];

    let cfg = AudioConfig::default();
    let wire_shared = StreamFormatDescriptor {
        sample_rate: 48_000,
        channels: 2,
        bits_per_sample: 32,
        valid_bits_per_sample: 32,
        is_float: true,
        is_dop: false,
        is_native_dsd: false,
    };

    for spec in &fixtures {
        run_ffmpeg(&ffmpeg, &spec.args);
        let path = dir.join(spec.filename);

        // Embed cover art in `cover.opus` using lofty after encoding so it carries a real METADATA_BLOCK_PICTURE.
        if spec.filename == "cover.opus" {
            use lofty::config::WriteOptions;
            use lofty::file::TaggedFileExt;
            use lofty::picture::{MimeType, Picture, PictureType};
            use lofty::probe::read_from_path;
            use lofty::tag::TagExt;

            let img = fs::read(&cover_png).expect("read cover.jpg");
            let mut tagged = read_from_path(&path).expect("read cover.opus");
            let tag = tagged.primary_tag_mut().expect("opus primary tag");
            let pic = Picture::unchecked(img)
                .pic_type(PictureType::CoverFront)
                .mime_type(MimeType::Jpeg)
                .build();
            tag.push_picture(pic);
            tag.save_to_path(&path, WriteOptions::default())
                .expect("save cover art to opus");
        }

        let meta = inspect_audio_file(&path, &covers, None);
        assert_eq!(
            meta.codec, spec.expected_codec,
            "[{}] expected codec {}, got {}",
            spec.filename, spec.expected_codec, meta.codec
        );
        assert!(meta.sample_rate > 0, "[{}] sample_rate must be > 0", spec.filename);
        assert!(
            meta.duration_ms >= 800,
            "[{}] duration_ms too short: {}",
            spec.filename,
            meta.duration_ms
        );
        if spec.check_tags {
            assert_eq!(meta.title, "Test Track", "[{}] title tag lost", spec.filename);
            assert_eq!(meta.artist, "Vesper Artist", "[{}] artist tag lost", spec.filename);
        }
        if spec.filename == "cover.opus" {
            assert!(meta.cover_path.is_some(), "[cover.opus] embedded cover art not extracted");
        }

        let req = TrackRequest::from_path(&path);
        let mut dec = open_decoder(&req, DsdMode::Pcm)
            .unwrap_or_else(|e| panic!("[{}] open_decoder failed: {e}", spec.filename));
        assert_eq!(
            dec.format().channels,
            spec.expected_channels,
            "[{}] channel count mismatch",
            spec.filename
        );

        let (mut f64_buf, mut i32_buf) = (Vec::new(), Vec::new());
        let mut sum_sq_f64 = 0.0_f64;
        let mut sum_sq_i32 = 0.0_f64;
        let mut total_samples = 0_usize;
        let mut total_frames = 0_usize;

        let mut dsp_shared = DspPipeline::new(
            dec.format(),
            &req,
            &cfg,
            48_000,
            wire_shared,
            OutputMode::WasapiShared,
        )
        .unwrap_or_else(|e| panic!("[{}] DspPipeline Shared init failed: {e}", spec.filename));
        let mut dsp_excl = DspPipeline::new(
            dec.format(),
            &req,
            &cfg,
            48_000,
            wire_shared,
            OutputMode::WasapiExclusive,
        )
        .unwrap_or_else(|e| panic!("[{}] DspPipeline Exclusive init failed: {e}", spec.filename));
        let (mut wire, mut fft) = (Vec::new(), Vec::new());

        loop {
            let n = dec
                .decode_next(&mut f64_buf, &mut i32_buf)
                .unwrap_or_else(|e| panic!("[{}] decode_next failed: {e}", spec.filename));
            if n == 0 {
                break;
            }
            for &s in &f64_buf {
                assert!(s.is_finite(), "[{}] non-finite f64 sample", spec.filename);
                sum_sq_f64 += s * s;
            }
            for &s in &i32_buf {
                sum_sq_i32 += (s as f64) * (s as f64);
            }
            total_samples += f64_buf.len();
            total_frames += n;

            dsp_shared
                .process(&f64_buf, &i32_buf, &mut wire, &mut fft)
                .unwrap_or_else(|e| panic!("[{}] DSP shared process failed: {e}", spec.filename));
            assert!(!wire.is_empty(), "[{}] DSP shared emitted empty bytes", spec.filename);

            dsp_excl
                .process(&f64_buf, &i32_buf, &mut wire, &mut fft)
                .unwrap_or_else(|e| panic!("[{}] DSP excl process failed: {e}", spec.filename));
            assert!(!wire.is_empty(), "[{}] DSP excl emitted empty bytes", spec.filename);
        }

        let rms_f64 = (sum_sq_f64 / total_samples.max(1) as f64).sqrt();
        let rms_i32 = (sum_sq_i32 / total_samples.max(1) as f64).sqrt();
        assert!(
            total_frames > 10_000,
            "[{}] too few decoded frames: {total_frames}",
            spec.filename
        );
        assert!(rms_f64 > 0.05, "[{}] decoded f64 audio near-silent: rms={rms_f64}", spec.filename);
        assert!(rms_i32 > 100.0, "[{}] decoded i32 audio near-silent: rms={rms_i32}", spec.filename);

        if spec.check_seek {
            let target_frame = dec.format().sample_rate as u64 / 2;
            dec.seek(target_frame)
                .unwrap_or_else(|e| panic!("[{}] seek failed: {e}", spec.filename));
            let mut post_seek_frames = 0usize;
            let mut post_sq = 0.0_f64;
            for _ in 0..8 {
                let n = dec
                    .decode_next(&mut f64_buf, &mut i32_buf)
                    .unwrap_or_else(|e| panic!("[{}] decode after seek failed: {e}", spec.filename));
                if n == 0 {
                    break;
                }
                post_seek_frames += n;
                post_sq += f64_buf.iter().map(|s| s * s).sum::<f64>();
            }
            assert!(
                post_seek_frames > 0 && post_sq > 0.0,
                "[{}] post-seek decode produced silence",
                spec.filename
            );
        }

        println!(
            "  OK {:22} codec={:4} sr={}Hz ch={} dur={}ms frames={} rms={:.3}",
            spec.filename, meta.codec, meta.sample_rate, meta.channels, meta.duration_ms, total_frames, rms_f64
        );
    }

    // Also verify Memory Play, offline Spectrogram, and R128/DR analyzer on Opus, M4A, and MP3.
    for extra in ["stereo.opus", "opus_in_m4a.m4a", "aac_in_m4a.m4a", "alac_in_m4a.m4a", "stereo.mp3"] {
        let p = dir.join(extra);
        let req = TrackRequest::from_path(&p);
        let mut dec = open_decoder(&req, DsdMode::Pcm).expect("open extra");
        match try_preload_track(dec.as_mut(), 64 * 1024 * 1024).expect("memory preload") {
            MemoryPreloadResult::Cached { bytes_used, .. } => assert!(bytes_used > 0),
            MemoryPreloadResult::SkippedOverBudget { .. } => panic!("[{extra}] unexpectedly over budget"),
        }
        let spec_data = compute_offline_spectrogram(&p, 32, 32).expect("spectrogram");
        assert_eq!(spec_data.bins.len(), 32 * 32);
        let r128 = analyze_track_loudness_and_dr(&req).expect("loudness & DR");
        assert!(r128.lufs.is_finite());
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mp4_animated_covers_are_ignored_and_pruned() {
    assert!(!is_supported_audio_path(Path::new("cover.mp4")));
    assert!(!is_indexable_audio_path(Path::new("SOS [E]/cover.mp4")));
    assert!(is_supported_audio_path(Path::new("track.m4a")));
    assert!(is_supported_audio_path(Path::new("track.opus")));
    assert!(is_indexable_audio_path(Path::new("disc.iso")));

    let dir = temp_dir("mp4_ignore");
    let covers = dir.join("covers");
    let db = LibraryDb::open(Path::new(":memory:")).expect("open mem db");

    // Put a fake `.mp4` animated cover alongside a valid `.opus` file in the same folder.
    let mp4_path = dir.join("cover.mp4");
    fs::write(&mp4_path, b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom").expect("write mp4");
    let opus_path = dir.join("song.opus");
    let silence_pkt = [0xFC_u8, 0xFF, 0xFE];
    let packets: Vec<&[u8]> = vec![&silence_pkt; 25];
    fs::write(&opus_path, build_ogg_opus_bytes(&packets, "Valid Song", "Artist")).expect("write opus");

    let count = scan_folders(
        &[dir.to_string_lossy().into_owned()],
        &db,
        &covers,
        |_| {},
    )
    .expect("scan folders");
    assert_eq!(count, 1, "only song.opus should be indexed; cover.mp4 must be ignored");
    let all = db.get_all_tracks().expect("get all tracks");
    assert_eq!(all.len(), 1);
    assert!(all[0].path.ends_with("song.opus"));

    // Simulate a legacy DB containing previously indexed `.mp4` alongside `.m4a`, `.flac`, `.iso`.
    let make_row = |path: &str, codec: &str| NewTrack {
        path: path.to_owned(),
        cue_start_frame: None,
        cue_end_frame: None,
        iso_area: None,
        iso_track_index: None,
        iso_start_lsn: None,
        iso_end_lsn: None,
        title: "T".to_owned(),
        artist: "A".to_owned(),
        album_artist: "A".to_owned(),
        album: "Al".to_owned(),
        composer: None,
        track_number: None,
        disc_number: None,
        year: None,
        genre: None,
        codec: codec.to_owned(),
        sample_rate: 44_100,
        bit_depth: 16,
        channels: 2,
        bitrate_kbps: None,
        duration_ms: 1000,
        cover_path: None,
        replay_gain_track_db: None,
        replay_gain_album_db: None,
        replay_gain_peak: None,
        canonical_album_key: None,
        edition_label: None,
        booklet_path: None,
        modified_secs: 0,
    };
    db.upsert_tracks(&[
        make_row(r"D:\Music\SOS\cover.mp4", "MP4"),
        make_row(r"D:\Music\Album\01.m4a", "AAC"),
        make_row(r"D:\Music\Album\02.flac", "FLAC"),
        make_row(r"D:\Music\SACD\album.iso", "SACD"),
    ])
    .expect("seed legacy rows");

    let pruned = db.prune_non_audio_tracks().expect("prune non-audio");
    assert_eq!(pruned, 1, "only the .mp4 row should be pruned");
    let remaining: Vec<String> = db
        .get_all_tracks()
        .expect("get remaining")
        .into_iter()
        .map(|t| t.path)
        .collect();
    assert!(!remaining.iter().any(|p| p.ends_with(".mp4")));
    assert!(remaining.iter().any(|p| p.ends_with("song.opus")));
    assert!(remaining.iter().any(|p| p.ends_with("01.m4a")));
    assert!(remaining.iter().any(|p| p.ends_with("02.flac")));
    assert!(remaining.iter().any(|p| p.ends_with("album.iso")));

    let _ = fs::remove_dir_all(&dir);
}
