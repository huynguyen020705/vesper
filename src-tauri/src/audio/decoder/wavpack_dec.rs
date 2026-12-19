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

enum WavPackInner {
    Pcm {
        samples_i32: Vec<i32>,
        samples_f64: Vec<f64>,
        cursor_frame: usize,
        total_frames: usize,
    },
    Dsd {
        /// Chronological MSB-first DSD bytes per channel (`dsd_planar[ch][byte]`).
        dsd_planar: Vec<Vec<u8>>,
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
            Self::open_dsd(&bytes, &req.path, dsd_mode, dsd_pcm)
        } else {
            Self::open_pcm(&bytes, &req.path)
        }
    }

    fn open_pcm(bytes: &[u8], path: &Path) -> Result<Self, AudioError> {
        let decoded = wavicle::decode_stream(bytes).map_err(|e| {
            AudioError::Decode(format!("WavPack PCM decode failed for '{}': {e:?}", path.display()))
        })?;
        let ch = decoded.channels.max(1) as usize;
        let bit_depth = decoded.bits_per_sample as u16;
        let total_frames = decoded.samples.len() / ch;

        let mut samples_f64 = Vec::with_capacity(decoded.samples.len());
        let mut samples_i32 = Vec::with_capacity(decoded.samples.len());

        if decoded.is_float {
            for &raw in &decoded.samples {
                let f = f32::from_bits(raw as u32) as f64;
                samples_f64.push(f);
                let i = (f * 8_388_607.0)
                    .round()
                    .clamp(-8_388_608.0, 8_388_607.0) as i32;
                samples_i32.push(i);
            }
        } else {
            let max_mag = (1u64 << bit_depth.saturating_sub(1).max(1)) as f64;
            for &s in &decoded.samples {
                samples_i32.push(s);
                samples_f64.push((s as f64) / max_mag);
            }
        }

        let bitrate_kbps = if total_frames > 0 && decoded.sample_rate > 0 {
            let secs = total_frames as f64 / decoded.sample_rate as f64;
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
                samples_i32,
                samples_f64,
                cursor_frame: 0,
                total_frames,
            },
        })
    }

    fn open_dsd(
        bytes: &[u8],
        path: &Path,
        dsd_mode: DsdMode,
        dsd_pcm: DsdPcmConfig,
    ) -> Result<Self, AudioError> {
        let mut pos = 0usize;
        let mut channels = 0usize;
        let mut byte_rate = 0u32;
        let mut dsd_planar: Vec<Vec<u8>> = Vec::new();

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

            if channels == 0 {
                channels = block_ch;
                dsd_planar = vec![Vec::new(); channels];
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
                    let rate_shift = payload[0];
                    let body = &payload[1..];
                    let dsd_data = decode_wavpack_dsd_block(body, block_samples, block_ch)?;
                    let _ = rate_shift;
                    for (c, plane) in dsd_planar.iter_mut().enumerate().take(block_ch) {
                        if c < dsd_data.len() {
                            plane.extend_from_slice(&dsd_data[c]);
                        }
                    }
                }
                sub_pos = data_start + total_bytes;
            }

            if !is_final {
                // Multi-channel non-final blocks handled gracefully by advancing to next block.
            }
            pos = block_end;
        }

        if channels == 0 || byte_rate == 0 || dsd_planar.iter().all(Vec::is_empty) {
            return Err(AudioError::Dsd(format!(
                "unsupported or empty WavPack DSD stream in '{}'",
                path.display()
            )));
        }

        // WavPack stores DSD sample rate in *bytes/sec*; actual 1-bit DSD rate is ×8.
        let dsd_rate = if byte_rate < 1_000_000 {
            byte_rate * 8
        } else {
            byte_rate
        };
        let bytes_per_ch = dsd_planar.iter().map(Vec::len).min().unwrap_or(0);
        let decimator = MultiStageDsdDecimator::new(dsd_rate, channels, dsd_pcm);
        let bppf = decimator.bytes_per_pcm_frame().max(1) as u64;

        let (out_rate, bit_depth, is_dop, is_native_dsd, total_frames) = match dsd_mode {
            DsdMode::DoP => (dsd_rate / 16, 24, true, false, Some((bytes_per_ch / 2) as u64)),
            DsdMode::NativeDsd => (dsd_rate / 8, 8, false, true, Some(bytes_per_ch as u64)),
            DsdMode::Pcm => (
                decimator.output_sample_rate(),
                24,
                false,
                false,
                Some(bytes_per_ch as u64 / bppf),
            ),
        };

        let format = AudioFormat {
            codec: CodecKind::WavPack,
            sample_rate: out_rate,
            channels: channels as u16,
            bit_depth,
            total_frames,
            bitrate_kbps: Some((dsd_rate * channels as u32) / 1000),
            is_dop,
            is_native_dsd,
            dsd_rate: Some(dsd_rate),
        };

        Ok(Self {
            format,
            inner: WavPackInner::Dsd {
                dsd_planar,
                pos_byte: 0,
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
                samples_i32,
                samples_f64,
                cursor_frame,
                total_frames,
            } => {
                if *cursor_frame >= *total_frames {
                    return Ok(0);
                }
                let take = (*total_frames - *cursor_frame).min(PCM_CHUNK_FRAMES);
                let start = *cursor_frame * ch;
                let end = (*cursor_frame + take) * ch;
                out_f64.extend_from_slice(&samples_f64[start..end]);
                out_i32.extend_from_slice(&samples_i32[start..end]);
                *cursor_frame += take;
                Ok(take)
            }
            WavPackInner::Dsd {
                dsd_planar,
                pos_byte,
                mode,
                dop_phase,
                decimator,
            } => {
                let avail_bytes = dsd_planar
                    .iter()
                    .map(|p| p.len().saturating_sub(*pos_byte))
                    .min()
                    .unwrap_or(0);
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
                dsd_planar,
                pos_byte,
                mode,
                dop_phase,
                decimator,
            } => {
                let max_bytes = dsd_planar.iter().map(Vec::len).min().unwrap_or(0) as u64;
                let bppf = match *mode {
                    DsdMode::DoP => 2u64,
                    DsdMode::NativeDsd => 1u64,
                    DsdMode::Pcm => decimator.bytes_per_pcm_frame().max(1) as u64,
                };
                let target_bytes = (frame * bppf).min(max_bytes);
                *pos_byte = target_bytes as usize;
                *dop_phase = !frame.is_multiple_of(2);
                decimator.reset();
                Ok(target_bytes / bppf)
            }
        }
    }

    fn is_dop(&self) -> bool {
        self.format.is_dop
    }

    fn is_native_dsd(&self) -> bool {
        self.format.is_native_dsd
    }
}
