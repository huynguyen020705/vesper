//! Milestone 2 (`v0.3.0`) verification tests:
//! - Multi-stage DSD-to-PCM decimator (Byte-LUT / half-band / Kaiser LPF & +6 dB gain)
//! - PCM → DSD Sigma-Delta modulator stability (no NaN/Inf) & DoP v1.1 markers
//! - Partitioned FFT Overlap-Save Convolution (Dirac identity, true-stereo 4-ch, IR resample)
//! - BS2B Crossfeed presets & bit-exact Off
//! - WavPack (`.wv`) PCM (via `wavicle`) and WavPack 5 DSD mode-0 decode + seek
//! - Synthetic SACD `.iso` (`SACDMTOC` + `SACDTwoCh` + `SACDTRL1/2` + `SACDTTxt`) & ITU-R BS.775 downmix
//! - SQLite `v0.1.0` → `v2` migration preserving favorites/playlists and creating `.bak-v0`

use std::f64::consts::PI;
use std::fs;
use std::path::PathBuf;

use hound::{SampleFormat, WavSpec, WavWriter};
use rusqlite::Connection;
use vesper_lib::audio::decoder::dsd::decimator::MultiStageDsdDecimator;
use vesper_lib::audio::decoder::sacd::downmix::downmix_frame_to_stereo;
use vesper_lib::audio::decoder::sacd::{parse_sacd_iso_tracks, SacdIsoDecoder};
use vesper_lib::audio::decoder::wavpack_dec::WavPackDecoder;
use vesper_lib::audio::decoder::AudioSourceDecoder;
use vesper_lib::audio::dsp::convolution::PartitionedConvolver;
use vesper_lib::audio::dsp::crossfeed::Bs2bCrossfeed;
use vesper_lib::audio::dsp::dsd_modulator::SigmaDeltaModulator;
use vesper_lib::audio::types::{
    ConvolutionConfig, CrossfeedConfig, CrossfeedPreset, DsdMode, DsdPcmConfig, PcmToDsdConfig,
    PcmToDsdOrder, PcmToDsdRate, TrackRequest,
};
use vesper_lib::library::db::{LibraryDb, LIBRARY_SCHEMA_VERSION};

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("vesper_m2_{name}"))
}

#[test]
fn dsd_multistage_decimator_rates_cutoffs_and_gain() {
    let dsd64 = 2_822_400;
    for target in [88_200, 176_400, 352_800] {
        let dec = MultiStageDsdDecimator::new(
            dsd64,
            2,
            DsdPcmConfig {
                target_rate_hz: target,
                lowpass_hz: 30_000,
                gain_db: 0.0,
            },
        );
        assert_eq!(dec.output_sample_rate(), target);
        assert!(dec.bytes_per_pcm_frame() >= 1);
    }

    // Alternating silence pattern `0x69` should stay near 0.0 for all cutoffs.
    for lpf in [24_000, 30_000, 50_000] {
        let mut dec = MultiStageDsdDecimator::new(
            dsd64,
            1,
            DsdPcmConfig {
                target_rate_hz: 176_400,
                lowpass_hz: lpf,
                gain_db: 6.0,
            },
        );
        let bppf = dec.bytes_per_pcm_frame();
        let silence = vec![0x69u8; bppf];
        let mut last = 0.0;
        for _ in 0..64 {
            last = dec.process_frame_channel(0, &silence);
        }
        assert!(last.abs() < 0.05, "silence output too large at LPF {lpf}: {last}");
    }

    // Verify +6 dB gain doubles amplitude vs +0 dB on constant positive density (`0xDD`, 6/8 ones).
    let run_dc = |gain_db: f64| -> f64 {
        let mut dec = MultiStageDsdDecimator::new(
            dsd64,
            1,
            DsdPcmConfig {
                target_rate_hz: 176_400,
                lowpass_hz: 30_000,
                gain_db,
            },
        );
        let bppf = dec.bytes_per_pcm_frame();
        let dc_bytes = vec![0xB5u8; bppf]; // 5/8 ones -> gentle +0.25 DC
        let mut y = 0.0;
        for _ in 0..160 {
            y = dec.process_frame_channel(0, &dc_bytes);
        }
        y
    };
    let y0 = run_dc(0.0);
    let y6 = run_dc(6.0);
    assert!(y0 > 0.1 && y6 > y0 * 1.8 && y6 <= 1.0, "y0={y0}, y6={y6}");
}

#[test]
fn pcm_to_dsd_modulator_stability_and_dop_markers() {
    let mut m7 = SigmaDeltaModulator::new(
        44_100,
        2,
        PcmToDsdConfig {
            rate: PcmToDsdRate::Dsd64,
            order: PcmToDsdOrder::Order7,
        },
    )
    .expect("DSD64 modulator should build");

    let mut pcm = Vec::with_capacity(1024 * 2);
    for i in 0..1024 {
        let s = (2.0 * PI * 1000.0 * i as f64 / 44_100.0).sin() * 0.8;
        pcm.push(s);
        pcm.push(-s);
    }
    let mut dop = Vec::new();
    m7.process_to_dop_i32(&pcm, &mut dop);
    assert!(!dop.is_empty());

    // Verify alternating DoP v1.1 markers (0x05 / 0xFA in MSB byte of 24-bit frame).
    let frames = dop.len() / 2;
    for f in 0..frames {
        let marker = ((dop[f * 2] as u32) >> 16) & 0xFF;
        let expected = if f % 2 == 0 { 0x05 } else { 0xFA };
        assert_eq!(marker, expected, "invalid DoP marker at frame {f}");
    }

    // Verify 5th-order DSD128 raw bytes mode emits non-empty valid bytes.
    let mut m5 = SigmaDeltaModulator::new(
        48_000,
        2,
        PcmToDsdConfig {
            rate: PcmToDsdRate::Dsd128,
            order: PcmToDsdOrder::Order5,
        },
    )
    .unwrap();
    let mut raw = Vec::new();
    m5.process_to_dsd_bytes(&pcm, &mut raw);
    assert!(!raw.is_empty());
}

#[test]
fn convolution_dirac_identity_true_stereo_and_ir_resample() {
    // 1. Dirac delta identity (stereo 2-ch)
    let mut ir_l = vec![0.0; 256];
    ir_l[0] = 1.0;
    let mut conv = PartitionedConvolver::new_from_planar(&[ir_l.clone(), ir_l], 1.0);

    let total_frames = 8192;
    let mut signal = Vec::with_capacity(total_frames * 2);
    for i in 0..total_frames {
        let v = (2.0 * PI * 440.0 * i as f64 / 48_000.0).sin() * 0.5;
        signal.push(v);
        signal.push(v * 0.5);
    }
    let original = signal.clone();
    let mut out_dirac = Vec::new();
    let mut out_tail = Vec::new();
    conv.process_interleaved(&signal, &mut out_dirac, 2);
    conv.flush(&mut out_tail, 2);
    out_dirac.extend_from_slice(&out_tail);

    // Startup latency is compensated — output matches input directly starting at frame 0.
    let max_err = (0..7000)
        .map(|f| (out_dirac[f * 2] - original[f * 2]).abs())
        .fold(0.0_f64, f64::max);
    assert!(max_err < 1e-9, "Dirac identity error too high: {max_err}");

    // 2. True-stereo 4-ch cross matrix (L->R only via LR impulse)
    let zeros = vec![0.0; 64];
    let mut impulse = vec![0.0; 64];
    impulse[0] = 1.0;
    let mut ts = PartitionedConvolver::new_from_planar(
        &[zeros.clone(), impulse, zeros.clone(), zeros],
        1.0,
    );
    let mut buf = vec![0.0; 6144 * 2];
    for f in 0..6144 {
        buf[f * 2] = 0.7; // L only
        buf[f * 2 + 1] = 0.0; // R silent
    }
    let mut ts_out = Vec::new();
    ts.process_interleaved(&buf, &mut ts_out, 2);
    assert!(ts_out[2500 * 2].abs() < 1e-6);
    assert!((ts_out[2500 * 2 + 1] - 0.7).abs() < 1e-6);

    // 3. WAV IR loading + automatic resampling (48 kHz IR -> 96 kHz target)
    let ir_path = temp_path("dirac_48k.wav");
    let spec = WavSpec {
        channels: 1,
        sample_rate: 48_000,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };
    let mut w = WavWriter::create(&ir_path, spec).unwrap();
    w.write_sample(1.0_f32).unwrap();
    for _ in 1..256 {
        w.write_sample(0.0_f32).unwrap();
    }
    w.finalize().unwrap();

    let cfg = ConvolutionConfig {
        enabled: true,
        ir_path: Some(ir_path.to_string_lossy().into_owned()),
        gain_db: 0.0,
        ir_channels: 1,
        ir_sample_rate: 48_000,
        ir_frames: 256,
    };
    assert!(PartitionedConvolver::from_config(&cfg, 96_000).unwrap().is_some());
    let _ = fs::remove_file(ir_path);
}

#[test]
fn bs2b_crossfeed_presets_and_bypass() {
    let mut off = Bs2bCrossfeed::new(48_000, CrossfeedConfig::default());
    assert!(!off.is_enabled());
    let mut s = vec![0.8, 0.0, -0.5, 0.25];
    let orig = s.clone();
    off.process_in_place(&mut s, 2);
    assert_eq!(s, orig);

    for preset in [
        CrossfeedPreset::Default,
        CrossfeedPreset::ChuMoy,
        CrossfeedPreset::JanMeier,
        CrossfeedPreset::Custom,
    ] {
        let mut xf = Bs2bCrossfeed::new(
            48_000,
            CrossfeedConfig {
                preset,
                fcut_hz: 800,
                feed_db: 7.0,
            },
        );
        assert!(xf.is_enabled());
        // Hard-panned Left input must bleed gently into Right channel.
        let mut buf = vec![0.0; 256 * 2];
        for f in 0..256 {
            buf[f * 2] = 0.8;
        }
        xf.process_in_place(&mut buf, 2);
        assert!(buf[200 * 2 + 1].abs() > 0.01, "preset {preset:?} should feed L->R");
    }
}

#[test]
fn wavpack_pcm_and_dsd_decode_and_seek() {
    // 1. PCM WavPack encoded via `wavicle`
    let wv_pcm_path = temp_path("test_pcm.wv");
    let frames = 2048usize;
    let mut pcm_samples = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let v = ((2.0 * PI * 440.0 * i as f64 / 44_100.0).sin() * 16_000.0).round() as i32;
        pcm_samples.push(v);
        pcm_samples.push(-v);
    }
    let encoded = wavicle::encode_int(
        wavicle::EncodeParams {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 16,
        },
        &pcm_samples,
    )
    .expect("wavicle encode should succeed");
    fs::write(&wv_pcm_path, encoded).unwrap();

    let mut dec = WavPackDecoder::open_with_config(
        &TrackRequest::from_path(&wv_pcm_path),
        DsdMode::DoP,
        DsdPcmConfig::default(),
    )
    .expect("WavPack PCM open should succeed");
    assert_eq!(dec.format().sample_rate, 44_100);
    assert_eq!(dec.format().channels, 2);

    let mut f64_buf = Vec::new();
    let mut i32_buf = Vec::new();
    let n = dec.decode_next(&mut f64_buf, &mut i32_buf).unwrap();
    assert_eq!(n, 1024);
    assert_eq!(i32_buf[0], pcm_samples[0]);
    assert_eq!(dec.seek(512).unwrap(), 512);
    let _ = fs::remove_file(wv_pcm_path);

    // 2. Minimal synthetic WavPack 5 DSD block (mode 0 uncompressed stereo).
    let wv_dsd_path = temp_path("test_dsd.wv");
    let block_samples = 256u32;
    let mut dsd_meta = vec![0u8, 0u8]; // rate_shift, encoding mode 0 = uncompressed
    dsd_meta.resize(2 + (block_samples as usize * 2), 0x69);
    let word_count = dsd_meta.len() / 2;
    let mut sub = vec![
        0x0E | 0x80, // ID_DSD_BLOCK | LARGE
        (word_count & 0xFF) as u8,
        ((word_count >> 8) & 0xFF) as u8,
        ((word_count >> 16) & 0xFF) as u8,
    ];
    sub.extend_from_slice(&dsd_meta);

    // Custom DSD byte-rate metadata (352,800 bytes/s -> 2,822,400 Hz DSD64).
    let sr: u32 = 352_800;
    sub.push(0x27 | 0x40); // ID_SAMPLE_RATE | ODD_SIZE
    sub.push(2); // 2 words = 4 bytes (3 valid)
    sub.push((sr & 0xFF) as u8);
    sub.push(((sr >> 8) & 0xFF) as u8);
    sub.push(((sr >> 16) & 0xFF) as u8);
    sub.push(0);

    let ck_size = (24 + sub.len()) as u32;
    let mut wv_bytes = Vec::new();
    wv_bytes.extend_from_slice(b"wvpk");
    wv_bytes.extend_from_slice(&ck_size.to_le_bytes());
    wv_bytes.extend_from_slice(&0x0410u16.to_le_bytes()); // version
    wv_bytes.push(0); // block_index_u8
    wv_bytes.push(0); // total_samples_u8
    wv_bytes.extend_from_slice(&block_samples.to_le_bytes()); // total_samples
    wv_bytes.extend_from_slice(&0u32.to_le_bytes()); // block_index
    wv_bytes.extend_from_slice(&block_samples.to_le_bytes()); // block_samples
    let flags: u32 = 0x8000_0000 | 0x0000_1800; // DSD_FLAG | INITIAL | FINAL
    wv_bytes.extend_from_slice(&flags.to_le_bytes());
    wv_bytes.extend_from_slice(&0u32.to_le_bytes()); // crc
    wv_bytes.extend_from_slice(&sub);
    fs::write(&wv_dsd_path, wv_bytes).unwrap();

    let mut dsd_dec = WavPackDecoder::open_with_config(
        &TrackRequest::from_path(&wv_dsd_path),
        DsdMode::NativeDsd,
        DsdPcmConfig::default(),
    )
    .expect("WavPack DSD open should succeed");
    assert!(dsd_dec.is_native_dsd());
    assert_eq!(dsd_dec.format().dsd_rate, Some(2_822_400));
    let n_dsd = dsd_dec.decode_next(&mut f64_buf, &mut i32_buf).unwrap();
    assert_eq!(n_dsd, 256);
    assert_eq!(i32_buf[0], 0x69);
    let _ = fs::remove_file(wv_dsd_path);
}

#[test]
fn sacd_iso_parser_decoder_and_bs775_downmix() {
    // 1. Build minimal synthetic 2048-byte sector SACD ISO image.
    let iso_path = temp_path("synthetic.iso");
    let total_sectors = 520usize;
    let mut img = vec![0u8; total_sectors * 2048];

    // LSN 510: SACDMTOC
    let mtoc = &mut img[510 * 2048..511 * 2048];
    mtoc[0..8].copy_from_slice(b"SACDMTOC");
    mtoc[16..26].copy_from_slice(b"Test SACD ");
    mtoc[80..90].copy_from_slice(b"Vesper Art");
    mtoc[144..146].copy_from_slice(&2025u16.to_be_bytes());
    mtoc[200..204].copy_from_slice(&512u32.to_be_bytes()); // two_ch_lsn

    // LSN 512: SACDTwoC area TOC
    let area = &mut img[512 * 2048..514 * 2048];
    area[0..8].copy_from_slice(b"SACDTwoC");
    area[68] = 2; // 2 channels
    area[69] = 2; // uncompressed DSD
    area[71] = 1; // 1 track

    let mut off = 128;
    area[off..off + 8].copy_from_slice(b"SACDTRL1");
    off += 8;
    area[off..off + 4].copy_from_slice(&515u32.to_be_bytes()); // start LSN
    off += 4;
    area[off..off + 8].copy_from_slice(b"SACDTRL2");
    off += 8;
    area[off..off + 4].copy_from_slice(&4u32.to_be_bytes()); // 4 sectors
    off += 4;
    area[off..off + 8].copy_from_slice(b"SACDTTxt");
    off += 8;
    area[off..off + 11].copy_from_slice(b"DSD Overtur");

    // Fill audio sectors 515..519 with DSD silence `0x69`.
    img[515 * 2048..519 * 2048].fill(0x69);
    fs::write(&iso_path, img).unwrap();

    let tracks = parse_sacd_iso_tracks(&iso_path).expect("SACD ISO should parse");
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].album, "Test SACD");
    assert_eq!(tracks[0].title, "DSD Overtur");
    assert_eq!(tracks[0].area, "stereo");

    let mut req = TrackRequest::from_path(&iso_path);
    req.iso_area = Some("stereo".to_owned());
    req.iso_track_index = Some(1);
    let mut dec = SacdIsoDecoder::open_with_config(&req, DsdMode::NativeDsd, DsdPcmConfig::default())
        .expect("SACD decoder should open");
    let mut f64_buf = Vec::new();
    let mut i32_buf = Vec::new();
    assert!(dec.decode_next(&mut f64_buf, &mut i32_buf).unwrap() > 0);
    assert_eq!(i32_buf[0], 0x69);
    let _ = fs::remove_file(iso_path);

    // 2. Verify ITU-R BS.775 5.1 -> 2.0 downmix stays bounded and drops LFE.
    let st = downmix_frame_to_stereo(&[1.0, 1.0, 1.0, 99.0, 1.0, 1.0]);
    assert!(st[0].abs() <= 1.0 && st[1].abs() <= 1.0);
    assert!(st[0] > 0.9);
}

#[test]
fn sqlite_v0_to_v2_migration_preserves_data_and_creates_backup() {
    let db_path = temp_path("legacy_v0.sqlite");
    let bak_path = temp_path("legacy_v0.sqlite.bak-v0");
    let _ = fs::remove_file(&db_path);
    let _ = fs::remove_file(&bak_path);

    // Create exact v0.1.0 schema (user_version = 0) with a favorite track and playlist.
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "
            CREATE TABLE watched_folders (path TEXT PRIMARY KEY);
            CREATE TABLE tracks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                path TEXT NOT NULL,
                cue_start_frame INTEGER,
                cue_end_frame INTEGER,
                title TEXT NOT NULL,
                artist TEXT NOT NULL,
                album_artist TEXT NOT NULL,
                album TEXT NOT NULL,
                track_number INTEGER,
                disc_number INTEGER,
                year INTEGER,
                genre TEXT,
                codec TEXT NOT NULL,
                sample_rate INTEGER NOT NULL,
                bit_depth INTEGER NOT NULL,
                channels INTEGER NOT NULL,
                bitrate_kbps INTEGER,
                duration_ms INTEGER NOT NULL,
                cover_path TEXT,
                is_favorite INTEGER NOT NULL DEFAULT 0,
                replay_gain_track_db REAL,
                replay_gain_album_db REAL,
                replay_gain_peak REAL,
                modified_secs INTEGER NOT NULL DEFAULT 0,
                UNIQUE(path, cue_start_frame)
            );
            CREATE TABLE playlists (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE);
            CREATE TABLE playlist_tracks (
                playlist_id INTEGER NOT NULL,
                track_id INTEGER NOT NULL,
                position INTEGER NOT NULL,
                PRIMARY KEY (playlist_id, track_id)
            );
            INSERT INTO tracks (path, title, artist, album_artist, album, codec, sample_rate, bit_depth, channels, duration_ms, is_favorite)
                VALUES ('C:\\Music\\kept.flac', 'Kept Song', 'Artist A', 'Artist A', 'Album A', 'FLAC', 96000, 24, 2, 180000, 1);
            INSERT INTO playlists (name) VALUES ('Audiophile Favs');
            INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (1, 1, 0);
            PRAGMA user_version = 0;
            ",
        )
        .unwrap();
    }

    let db = LibraryDb::open(&db_path).expect("migration to v2 should succeed");
    assert!(bak_path.exists(), "backup file should be created before migration");

    let tracks = db.get_all_tracks().unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].title, "Kept Song");
    assert!(tracks[0].is_favorite);
    let pls = db.get_playlist_tracks(1).unwrap();
    assert_eq!(pls.len(), 1);

    drop(db);
    let conn = Connection::open(&db_path).unwrap();
    let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(ver, LIBRARY_SCHEMA_VERSION);
    drop(conn);

    let _ = fs::remove_file(db_path);
    let _ = fs::remove_file(bak_path);
    let _ = fs::remove_file(temp_path("legacy_v0.sqlite-wal"));
    let _ = fs::remove_file(temp_path("legacy_v0.sqlite-shm"));
}
