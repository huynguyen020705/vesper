//! WavPack (`.wv`) decoder supporting both lossless PCM (via pure-Rust `wavicle`)
//! and WavPack 5 DSD (pure-Rust `wvpk` block + `ID_DSD_BLOCK` decoder feeding
//! Native DSD, DoP v1.1, or the 3-stage DSD-to-PCM decimator).

use std::fs;
use std::path::Path;

use crate::audio::decoder::dsd::decimator::MultiStageDsdDecimator;
use crate::audio::decoder::AudioSourceDecoder;
use crate::audio::types::{AudioError, AudioFormat, CodecKind, DsdMode, DsdPcmConfig, TrackRequest};

const WVPK_MAGIC: &[u8; 4] = b"wvpk";
const WV_FLAG_DSD: u32 = 0x8000_0000;
const WV_FLAG_MONO: u32 = 0x0000_0004;
const WV_FLAG_FINAL_BLOCK: u32 = 0x0000_1000;
const WV_META_ID_DSD_BLOCK: u8 = 0x0E;
const WV_META_ID_SAMPLE_RATE: u8 = 0x27;
const WV_META_FLAG_ODD_SIZE: u8 = 0x40;
const WV_META_FLAG_LARGE: u8 = 0x80;

const WV_STANDARD_RATES: [u32; 15] = [
    6_000, 8_000, 9_600, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 64_000,
    88_200, 96_000, 192_000,
];

const PCM_CHUNK_FRAMES: usize = 1024;
const DSD_DOP_CHUNK_FRAMES: usize = 512;
const DSD_PCM_CHUNK_FRAMES: usize = 256;

enum CompactWvPcm {
    Int {
        samples: Vec<i32>,
        inv_scale: f64,
    },
    Float {
        samples: Vec<f32>,
    },
}

enum WavPackInner {
    Pcm {
        pcm: CompactWvPcm,
        cursor_frame: usize,
        total_frames: usize,
    },
    Dsd {
        /// Chronological MSB-first DSD bytes per channel (`dsd_planar[ch][byte]`).
        dsd_planar: Vec<Vec<u8>>,
        start_byte: usize,
        end_byte: usize,
        pos_byte: usize,
        mode: DsdMode,
        dop_phase: bool,
        decimator: MultiStageDsdDecimator,
    },
}

/// Pure-Rust decoder for WavPack `.wv` PCM and WavPack 5 DSD files.
pub struct WavPackDecoder {
    format: AudioFormat,
    inner: WavPackInner,
}

impl WavPackDecoder {
    /// Opens a `.wv` file using the requested `dsd_mode` and `dsd_pcm` settings.
    pub fn open_with_config(
        req: &TrackRequest,
        dsd_mode: DsdMode,
        dsd_pcm: DsdPcmConfig,
    ) -> Result<Self, AudioError> {
        let bytes = fs::read(&req.path)?;
        if bytes.len() < 32 || &bytes[0..4] != WVPK_MAGIC {
            return Err(AudioError::Decode(format!(
                "invalid WavPack header in '{}'",
                req.path.display()
            )));
        }
        let flags = u32::from_le_bytes(bytes[24..28].try_into().unwrap_or([0; 4]));
        if (flags & WV_FLAG_DSD) != 0 {
            Self::open_dsd(&bytes, req, dsd_mode, dsd_pcm)
        } else {
            Self::open_pcm(&bytes, req)
        }
    }

    fn open_pcm(bytes: &[u8], req: &TrackRequest) -> Result<Self, AudioError> {
        let path: &Path = &req.path;
        let decoded = wavicle::decode_stream(bytes).map_err(|e| {
            AudioError::Decode(format!("WavPack PCM decode failed for '{}': {e:?}", path.display()))
        })?;
        let ch = decoded.channels.max(1) as usize;
        let bit_depth = decoded.bits_per_sample.max(8) as u16;
        let raw_total_frames = decoded.samples.len() / ch;

        // Apply optional `.cue` frame boundaries.
        let start_frame = req.start_frame.unwrap_or(0).min(raw_total_frames as u64) as usize;
        let end_frame = req
            .end_frame
            .map(|e| e.min(raw_total_frames as u64) as usize)
            .unwrap_or(raw_total_frames)
            .max(start_frame);
        let total_frames = end_frame - start_frame;
        let slice = &decoded.samples[start_frame * ch..end_frame * ch];

        let pcm = if decoded.is_float {
            let samples: Vec<f32> = slice.iter().map(|&raw| f32::from_bits(raw as u32)).collect();
            CompactWvPcm::Float { samples }
        } else {
            let inv_scale = 1.0 / (1_i64 << (bit_depth.clamp(8, 32) - 1)) as f64;
            CompactWvPcm::Int {
                samples: slice.to_vec(),
                inv_scale,
            }
        };

        let bitrate_kbps = if raw_total_frames > 0 && decoded.sample_rate > 0 {
            let secs = raw_total_frames as f64 / decoded.sample_rate as f64;
            Some(((bytes.len() as f64 * 8.0) / secs / 1000.0).round() as u32)
        } else {
            None
        };

        let format = AudioFormat {
            codec: CodecKind::WavPack,
            sample_rate: decoded.sample_rate,
            channels: decoded.channels as u16,
            bit_depth: if decoded.is_float { 32 } else { bit_depth },
            total_frames: Some(total_frames as u64),
            bitrate_kbps,
            is_dop: false,
            is_native_dsd: false,
            dsd_rate: None,
        };

        Ok(Self {
            format,
            inner: WavPackInner::Pcm {
                pcm,
                cursor_frame: 0,
                total_frames,
            },
        })
    }

    fn open_dsd(
        bytes: &[u8],
        req: &TrackRequest,
        dsd_mode: DsdMode,
        dsd_pcm: DsdPcmConfig,
    ) -> Result<Self, AudioError> {
        let path: &Path = &req.path;
        let mut pos = 0usize;
        let mut byte_rate = 0u32;
        let mut rate_shift: u8 = 0;
        let mut dsd_planar: Vec<Vec<u8>> = Vec::new();
        let mut ch_offset = 0usize;

        while pos + 32 <= bytes.len() {
            if &bytes[pos..pos + 4] != WVPK_MAGIC {
                break;
            }
            let ck_size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap_or([0; 4])) as usize;
            let block_end = (pos + 8 + ck_size).min(bytes.len());
            if block_end < pos + 32 {
                break;
            }
            let flags = u32::from_le_bytes(bytes[pos + 24..pos + 28].try_into().unwrap_or([0; 4]));
            let block_samples = u32::from_le_bytes(bytes[pos + 20..pos + 24].try_into().unwrap_or([0; 4])) as usize;
            let is_mono = (flags & WV_FLAG_MONO) != 0;
            let block_ch = if is_mono { 1 } else { 2 };
            let is_final = (flags & WV_FLAG_FINAL_BLOCK) != 0;

            if ch_offset + block_ch > dsd_planar.len() {
                dsd_planar.resize_with(ch_offset + block_ch, Vec::new);
            }

            let sr_idx = ((flags >> 23) & 0x0F) as usize;
            if sr_idx < WV_STANDARD_RATES.len() && byte_rate == 0 {
                byte_rate = WV_STANDARD_RATES[sr_idx];
            }

            // Walk metadata sub-blocks inside this `wvpk` block.
            let mut sub_pos = pos + 32;
            while sub_pos + 2 <= block_end {
                let id_byte = bytes[sub_pos];
                let id = id_byte & 0x3F;
                let odd = (id_byte & WV_META_FLAG_ODD_SIZE) != 0;
                let large = (id_byte & WV_META_FLAG_LARGE) != 0;
                let (word_count, hdr_len) = if large {
                    if sub_pos + 4 > block_end {
                        break;
                    }
                    let wc = (bytes[sub_pos + 1] as usize)
                        | ((bytes[sub_pos + 2] as usize) << 8)
                        | ((bytes[sub_pos + 3] as usize) << 16);
                    (wc, 4)
                } else {
                    (bytes[sub_pos + 1] as usize, 2)
                };
                let data_start = sub_pos + hdr_len;
                let total_bytes = word_count * 2;
                let valid_bytes = if odd && total_bytes > 0 {
                    total_bytes - 1
                } else {
                    total_bytes
                };
                if data_start + total_bytes > block_end {
                    break;
                }
                let payload = &bytes[data_start..data_start + valid_bytes];
                if id == WV_META_ID_SAMPLE_RATE && payload.len() >= 3 {
                    let sr = (payload[0] as u32)
                        | ((payload[1] as u32) << 8)
                        | ((payload[2] as u32) << 16);
                    if sr > 0 {
                        byte_rate = sr;
                    }
                } else if id == WV_META_ID_DSD_BLOCK && !payload.is_empty() && block_samples > 0 {
                    rate_shift = payload[0].min(8);
                    let body = &payload[1..];
                    let dsd_data = decode_wavpack_dsd_block(body, block_samples, block_ch)?;
                    for (c, plane_data) in dsd_data.into_iter().enumerate().take(block_ch) {
                        dsd_planar[ch_offset + c].extend_from_slice(&plane_data);
                    }
                }
                sub_pos = data_start + total_bytes;
            }

            if is_final {
                ch_offset = 0;
            } else {
                ch_offset += block_ch;
            }
            pos = block_end;
        }

        let channels = dsd_planar.len();
        if channels == 0 || byte_rate == 0 || dsd_planar.iter().all(Vec::is_empty) {
            return Err(AudioError::Dsd(format!(
                "unsupported or empty WavPack DSD stream in '{}'",
                path.display()
            )));
        }

        // WavPack stores DSD sample rate in bytes/sec scaled down by `rate_shift`;
        // shift left to restore true byte rate, then ×8 for the 1-bit DSD rate.
        let actual_byte_rate = byte_rate.saturating_mul(1u32 << rate_shift);
        let dsd_rate = actual_byte_rate.saturating_mul(8);
        let bytes_per_ch = dsd_planar.iter().map(Vec::len).min().unwrap_or(0);
        let decimator = MultiStageDsdDecimator::new(dsd_rate, channels, dsd_pcm);
        let bppf = match dsd_mode {
            DsdMode::DoP => 2usize,
            DsdMode::NativeDsd => 1usize,
            DsdMode::Pcm => decimator.bytes_per_pcm_frame().max(1),
        };

        let start_byte = req
            .start_frame
            .unwrap_or(0)
            .saturating_mul(bppf as u64)
            .min(bytes_per_ch as u64) as usize;
        let end_byte = req
            .end_frame
            .map(|e| e.saturating_mul(bppf as u64).min(bytes_per_ch as u64) as usize)
            .unwrap_or(bytes_per_ch)
            .max(start_byte);
        let window_bytes = (end_byte - start_byte) as u64;

        let (out_rate, bit_depth, is_dop, is_native_dsd, total_frames) = match dsd_mode {
            DsdMode::DoP => (dsd_rate / 16, 24, true, false, Some(window_bytes / 2)),
            DsdMode::NativeDsd => (dsd_rate / 8, 8, false, true, Some(window_bytes)),
            DsdMode::Pcm => (
                decimator.output_sample_rate(),
                24,
                false,
                false,
                Some(window_bytes / bppf as u64),
            ),
        };

        let format = AudioFormat {
            codec: CodecKind::WavPack,
            sample_rate: out_rate,
            channels: channels as u16,
            bit_depth,
            total_frames,
            bitrate_kbps: Some((dsd_rate.saturating_mul(channels as u32)) / 1000),
            is_dop,
            is_native_dsd,
            dsd_rate: Some(dsd_rate),
        };

        Ok(Self {
            format,
            inner: WavPackInner::Dsd {
                dsd_planar,
                start_byte,
                end_byte,
                pos_byte: start_byte,
                mode: dsd_mode,
                dop_phase: false,
                decimator,
            },
        })
    }
}

/// Decodes a WavPack 5 `ID_DSD_BLOCK` payload (supports mode 0 uncompressed MSB-first bytes).
fn decode_wavpack_dsd_block(
    body: &[u8],
    block_samples: usize,
    channels: usize,
) -> Result<Vec<Vec<u8>>, AudioError> {
    if body.is_empty() {
        return Ok(vec![Vec::new(); channels]);
    }
    let encoding_mode = body[0];
    let data = &body[1..];
    match encoding_mode {
        0 => {
            // Uncompressed byte-interleaved DSD bytes (MSB-first chronological order).
            let mut planar = vec![Vec::with_capacity(block_samples); channels];
            let frames = (data.len() / channels).min(block_samples);
            for frame in data[..frames * channels].chunks_exact(channels) {
                for (c, &b) in frame.iter().enumerate() {
                    planar[c].push(b);
                }
            }
            Ok(planar)
        }
        other => Err(AudioError::Dsd(format!(
            "WavPack DSD compression mode {other} is not yet supported in pure-Rust decoder (use uncompressed mode 0 or libwavpack)"
        ))),
    }
}

impl AudioSourceDecoder for WavPackDecoder {
    fn format(&self) -> &AudioFormat {
        &self.format
    }

    fn decode_next(
        &mut self,
        out_f64: &mut Vec<f64>,
        out_i32: &mut Vec<i32>,
    ) -> Result<usize, AudioError> {
        out_f64.clear();
        out_i32.clear();
        let ch = self.format.channels.max(1) as usize;

        match &mut self.inner {
            WavPackInner::Pcm {
                pcm,
                cursor_frame,
                total_frames,
            } => {
                if *cursor_frame >= *total_frames {
                    return Ok(0);
                }
                let take = (*total_frames - *cursor_frame).min(PCM_CHUNK_FRAMES);
                let start = *cursor_frame * ch;
                let end = (*cursor_frame + take) * ch;
                match pcm {
                    CompactWvPcm::Int { samples, inv_scale } => {
                        out_i32.extend_from_slice(&samples[start..end]);
                        out_f64.reserve(end - start);
                        let inv = *inv_scale;
                        for &s in &samples[start..end] {
                            out_f64.push(s as f64 * inv);
                        }
                    }
                    CompactWvPcm::Float { samples } => {
                        out_f64.reserve(end - start);
                        out_i32.reserve(end - start);
                        for &s in &samples[start..end] {
                            let f = s as f64;
                            out_f64.push(f);
                            let i = (f * 2_147_483_648.0)
                                .round()
                                .clamp(i32::MIN as f64, i32::MAX as f64) as i32;
                            out_i32.push(i);
                        }
                    }
                }
                *cursor_frame += take;
                Ok(take)
            }
            WavPackInner::Dsd {
                dsd_planar,
                end_byte,
                pos_byte,
                mode,
                dop_phase,
                decimator,
                ..
            } => {
                let avail_bytes = (*end_byte).saturating_sub(*pos_byte);
                match *mode {
                    DsdMode::NativeDsd => {
                        let take = avail_bytes.min(1024);
                        if take == 0 {
                            return Ok(0);
                        }
                        for f in 0..take {
                            for plane in dsd_planar.iter().take(ch) {
                                let b = plane[*pos_byte + f];
                                out_i32.push(b as i32);
                                out_f64.push((b.count_ones() as f64 - 4.0) * 0.25);
                            }
                        }
                        *pos_byte += take;
                        Ok(take)
                    }
                    DsdMode::DoP => {
                        let frames = (avail_bytes / 2).min(DSD_DOP_CHUNK_FRAMES);
                        if frames == 0 {
                            return Ok(0);
                        }
                        for f in 0..frames {
                            let marker: u32 = if *dop_phase { 0xFA } else { 0x05 };
                            *dop_phase = !*dop_phase;
                            for plane in dsd_planar.iter().take(ch) {
                                let hi = plane[*pos_byte + f * 2] as u32;
                                let lo = plane[*pos_byte + f * 2 + 1] as u32;
                                let word = (marker << 16) | (hi << 8) | lo;
                                let signed = if (word & 0x0080_0000) != 0 {
                                    (word | 0xFF00_0000) as i32
                                } else {
                                    word as i32
                                };
                                out_i32.push(signed);
                                out_f64.push(signed as f64 / 8_388_608.0);
                            }
                        }
                        *pos_byte += frames * 2;
                        Ok(frames)
                    }
                    DsdMode::Pcm => {
                        let bppf = decimator.bytes_per_pcm_frame().max(1);
                        let frames = (avail_bytes / bppf).min(DSD_PCM_CHUNK_FRAMES);
                        if frames == 0 {
                            return Ok(0);
                        }
                        for f in 0..frames {
                            let start = *pos_byte + f * bppf;
                            let end = start + bppf;
                            for (c, plane) in dsd_planar.iter().enumerate().take(ch) {
                                let y = decimator.process_frame_channel(c, &plane[start..end]);
                                out_f64.push(y);
                                let s24 = (y * 8_388_607.0)
                                    .round()
                                    .clamp(-8_388_608.0, 8_388_607.0) as i32;
                                out_i32.push(s24);
                            }
                        }
                        *pos_byte += frames * bppf;
                        Ok(frames)
                    }
                }
            }
        }
    }

    fn seek(&mut self, frame: u64) -> Result<u64, AudioError> {
        match &mut self.inner {
            WavPackInner::Pcm {
                cursor_frame,
                total_frames,
                ..
            } => {
                let target = (frame as usize).min(*total_frames);
                *cursor_frame = target;
                Ok(target as u64)
            }
            WavPackInner::Dsd {
                start_byte,
                end_byte,
                pos_byte,
                mode,
                dop_phase,
                decimator,
                ..
            } => {
                let window_bytes = (*end_byte).saturating_sub(*start_byte) as u64;
                let bppf = match *mode {
                    DsdMode::DoP => 2u64,
                    DsdMode::NativeDsd => 1u64,
                    DsdMode::Pcm => decimator.bytes_per_pcm_frame().max(1) as u64,
                };
                let rel_bytes = (frame.saturating_mul(bppf)).min(window_bytes);
                *pos_byte = *start_byte + rel_bytes as usize;
                *dop_phase = !frame.is_multiple_of(2);
                decimator.reset();
                Ok(rel_bytes / bppf)
            }
        }
    }

    fn is_dop(&self) -> bool {
        self.format.is_dop
    }

    fn is_native_dsd(&self) -> bool {
        self.format.is_native_dsd
    }

    fn is_memory_cached(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_wv_dsd_block(
        byte_rate: u32,
        rate_shift: u8,
        block_samples: u32,
        is_mono: bool,
        is_initial: bool,
        is_final: bool,
        fill_byte: u8,
    ) -> Vec<u8> {
        let ch = if is_mono { 1 } else { 2 };
        let mut dsd_meta = vec![rate_shift, 0u8]; // rate_shift, mode 0 uncompressed
        dsd_meta.resize(2 + block_samples as usize * ch, fill_byte);
        let word_count = dsd_meta.len() / 2;
        let mut sub = vec![
            WV_META_ID_DSD_BLOCK | WV_META_FLAG_LARGE,
            (word_count & 0xFF) as u8,
            ((word_count >> 8) & 0xFF) as u8,
            ((word_count >> 16) & 0xFF) as u8,
        ];
        sub.extend_from_slice(&dsd_meta);
        if is_initial {
            sub.push(WV_META_ID_SAMPLE_RATE | WV_META_FLAG_ODD_SIZE);
            sub.push(2);
            sub.push((byte_rate & 0xFF) as u8);
            sub.push(((byte_rate >> 8) & 0xFF) as u8);
            sub.push(((byte_rate >> 16) & 0xFF) as u8);
            sub.push(0);
        }

        let ck_size = (24 + sub.len()) as u32;
        let mut out = Vec::new();
        out.extend_from_slice(WVPK_MAGIC);
        out.extend_from_slice(&ck_size.to_le_bytes());
        out.extend_from_slice(&0x0410u16.to_le_bytes());
        out.push(0);
        out.push(0);
        out.extend_from_slice(&block_samples.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&block_samples.to_le_bytes());
        let mut flags = WV_FLAG_DSD;
        if is_mono {
            flags |= WV_FLAG_MONO;
        }
        if is_initial {
            flags |= 0x0000_0800;
        }
        if is_final {
            flags |= WV_FLAG_FINAL_BLOCK;
        }
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&sub);
        out
    }

    #[test]
    fn wavpack_dsd_applies_rate_shift_and_multichannel_blocks() {
        let path = std::env::temp_dir().join(format!("vesper_wv_dsd_shift_{}.wv", std::process::id()));
        // 4ch DSD128 built from 2 stereo blocks (non-final + final) with rate_shift = 1.
        let mut data = build_wv_dsd_block(352_800, 1, 64, false, true, false, 0x11);
        data.extend_from_slice(&build_wv_dsd_block(352_800, 1, 64, false, false, true, 0x22));
        fs::write(&path, data).unwrap();

        let mut dec = WavPackDecoder::open_with_config(
            &TrackRequest::from_path(&path),
            DsdMode::NativeDsd,
            DsdPcmConfig::default(),
        )
        .expect("open multi-ch DSD128");
        assert_eq!(dec.format().channels, 4);
        assert_eq!(dec.format().dsd_rate, Some(5_644_800));
        assert!(dec.is_memory_cached());

        let mut f64_buf = Vec::new();
        let mut i32_buf = Vec::new();
        assert_eq!(dec.decode_next(&mut f64_buf, &mut i32_buf).unwrap(), 64);
        assert_eq!(i32_buf[0], 0x11);
        assert_eq!(i32_buf[1], 0x11);
        assert_eq!(i32_buf[2], 0x22);
        assert_eq!(i32_buf[3], 0x22);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn wavpack_pcm_respects_cue_bounds_and_float_scale() {
        let path = std::env::temp_dir().join(format!("vesper_wv_cue_{}.wv", std::process::id()));
        let frames = 2048usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            samples.push(i as i32);
            samples.push(-(i as i32));
        }
        let encoded = wavicle::encode_int(
            wavicle::EncodeParams {
                channels: 2,
                sample_rate: 44_100,
                bits_per_sample: 16,
            },
            &samples,
        )
        .unwrap();
        fs::write(&path, encoded).unwrap();

        let mut req = TrackRequest::from_path(&path);
        req.start_frame = Some(500);
        req.end_frame = Some(900);
        let mut dec = WavPackDecoder::open_with_config(&req, DsdMode::DoP, DsdPcmConfig::default())
            .expect("open sliced wv");
        assert_eq!(dec.format().total_frames, Some(400));
        assert!(dec.is_memory_cached());

        let mut f64_buf = Vec::new();
        let mut i32_buf = Vec::new();
        assert_eq!(dec.decode_next(&mut f64_buf, &mut i32_buf).unwrap(), 400);
        assert_eq!(i32_buf[0], 500);
        assert_eq!(i32_buf[1], -500);
        assert_eq!(dec.decode_next(&mut f64_buf, &mut i32_buf).unwrap(), 0);
        assert_eq!(dec.seek(100).unwrap(), 100);
        assert_eq!(dec.decode_next(&mut f64_buf, &mut i32_buf).unwrap(), 300);
        assert_eq!(i32_buf[0], 600);
        let _ = fs::remove_file(&path);

        // Verify CompactWvPcm::Float matches full-scale 32-bit without -48 dB mismatch.
        let mut float_dec = WavPackDecoder {
            format: AudioFormat {
                codec: CodecKind::WavPack,
                sample_rate: 48_000,
                channels: 2,
                bit_depth: 32,
                total_frames: Some(2),
                bitrate_kbps: None,
                is_dop: false,
                is_native_dsd: false,
                dsd_rate: None,
            },
            inner: WavPackInner::Pcm {
                pcm: CompactWvPcm::Float {
                    samples: vec![0.5, -0.5, 1.15, -1.15],
                },
                cursor_frame: 0,
                total_frames: 2,
            },
        };
        assert_eq!(float_dec.decode_next(&mut f64_buf, &mut i32_buf).unwrap(), 2);
        assert!((f64_buf[0] - 0.5).abs() < 1e-6);
        assert!((f64_buf[2] - 1.15).abs() < 1e-6);
        assert_eq!(i32_buf[0], 1_073_741_824);
        assert_eq!(i32_buf[1], -1_073_741_824);
    }
}
