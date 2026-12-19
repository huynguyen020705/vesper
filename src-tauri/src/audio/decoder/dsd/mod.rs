//! Native pure-Rust DSD (`.dsf` / `.dff`) parser with DoP v1.1, Native DSD,
//! and 3-stage polyphase/half-band FIR DSD-to-PCM decimation.

pub mod decimator;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use crate::audio::decoder::dsd::decimator::MultiStageDsdDecimator;
use crate::audio::decoder::AudioSourceDecoder;
use crate::audio::types::{AudioError, AudioFormat, CodecKind, DsdMode, DsdPcmConfig, TrackRequest};

/// Container format for DSD files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DsdContainer {
    /// Sony DSF: LSB-first bytes, planar per-channel blocks of `block_size` bytes.
    Dsf { block_size: usize },
    /// Philips DSDIFF (`.dff`): MSB-first bytes, byte-interleaved across channels.
    Dff,
}

/// Pure-Rust decoder for `.dsf` and `.dff` DSD64/128/256/512 streams.
pub struct DsdDecoder {
    file: File,
    container: DsdContainer,
    data_offset: u64,
    data_len: u64,
    dsd_rate: u32,
    channels: u16,
    sample_count_per_ch: u64,
    mode: DsdMode,
    audio_format: AudioFormat,
    /// Current byte offset consumed per channel (in DSD bytes).
    pos_byte_per_ch: u64,
    /// Alternating DoP v1.1 marker state (`false` -> `0x05`, `true` -> `0xFA`).
    dop_phase: bool,
    /// Raw block scratch buffer read from disk.
    raw_buf: Vec<u8>,
    /// Multi-stage polyphase / half-band DSD-to-PCM decimator.
    decimator: MultiStageDsdDecimator,
}

const DOP_FRAMES_PER_CHUNK: usize = 512;
const PCM_FRAMES_PER_CHUNK: usize = 256;

struct DsdHeader {
    container: DsdContainer,
    data_offset: u64,
    data_len: u64,
    dsd_rate: u32,
    channels: u16,
    sample_count_per_ch: u64,
    codec: CodecKind,
}

impl DsdDecoder {
    /// Opens a `.dsf` or `.dff` file using default [`DsdPcmConfig`].
    pub fn open(req: &TrackRequest, mode: DsdMode) -> Result<Self, AudioError> {
        Self::open_with_config(req, mode, DsdPcmConfig::default())
    }

    /// Opens a `.dsf` or `.dff` file in DoP v1.1, Native DSD, or Multi-Stage DSD-to-PCM mode.
    pub fn open_with_config(
        req: &TrackRequest,
        mode: DsdMode,
        dsd_pcm: DsdPcmConfig,
    ) -> Result<Self, AudioError> {
        let mut file = File::open(&req.path)?;
        let mut magic = [0u8; 4];
        file.read_exact(&mut magic)?;
        file.seek(SeekFrom::Start(0))?;

        let DsdHeader {
            container,
            data_offset,
            data_len,
            dsd_rate,
            channels,
            sample_count_per_ch,
            codec,
        } = match &magic {
            b"DSD " => parse_dsf(&mut file)?,
            b"FRM8" => parse_dff(&mut file)?,
            _ => {
                return Err(AudioError::Dsd(format!(
                    "unrecognized DSD header in {}",
                    req.path.display()
                )));
            }
        };

        if channels == 0 || dsd_rate == 0 {
            return Err(AudioError::Dsd("invalid channel count or DSD rate".to_owned()));
        }

        let decimator = MultiStageDsdDecimator::new(dsd_rate, channels as usize, dsd_pcm);
        let bppf = decimator.bytes_per_pcm_frame().max(1) as u64;

        let (out_rate, bit_depth, is_dop, is_native_dsd, total_frames) = match mode {
            DsdMode::DoP => (
                dsd_rate / 16,
                24,
                true,
                false,
                Some(sample_count_per_ch / 16),
            ),
            DsdMode::NativeDsd => (
                dsd_rate / 8,
                8,
                false,
                true,
                Some(sample_count_per_ch / 8),
            ),
            DsdMode::Pcm => (
                decimator.output_sample_rate(),
                24,
                false,
                false,
                Some((sample_count_per_ch / 8) / bppf),
            ),
        };

        let audio_format = AudioFormat {
            codec,
            sample_rate: out_rate,
            channels,
            bit_depth,
            total_frames,
            bitrate_kbps: Some((dsd_rate * channels as u32) / 1000),
            is_dop,
            is_native_dsd,
            dsd_rate: Some(dsd_rate),
        };

        Ok(Self {
            file,
            container,
            data_offset,
            data_len,
            dsd_rate,
            channels,
            sample_count_per_ch,
            mode,
            audio_format,
            pos_byte_per_ch: 0,
            dop_phase: false,
            raw_buf: Vec::new(),
            decimator,
        })
    }

    /// Reads `bytes_per_ch` DSD bytes per channel in MSB-first chronological bit order.
    fn read_msb_bytes_per_channel(
        &mut self,
        bytes_per_ch: usize,
        out_planar: &mut [Vec<u8>],
    ) -> Result<usize, AudioError> {
        let ch = self.channels as usize;
        let max_bytes_per_ch = (self.sample_count_per_ch / 8).saturating_sub(self.pos_byte_per_ch);
        let to_read = bytes_per_ch.min(max_bytes_per_ch as usize);
        if to_read == 0 {
            return Ok(0);
        }

        for p in out_planar.iter_mut() {
            p.clear();
            p.reserve(to_read);
        }

        match self.container {
            DsdContainer::Dsf { block_size } => {
                let mut produced = 0usize;
                while produced < to_read {
                    let block_idx = (self.pos_byte_per_ch + produced as u64) / block_size as u64;
                    let offset_in_block =
                        ((self.pos_byte_per_ch + produced as u64) % block_size as u64) as usize;
                    let take = (block_size - offset_in_block).min(to_read - produced);
                    let stride = block_size * ch;

                    for (c, plane) in out_planar.iter_mut().enumerate().take(ch) {
                        let file_pos = self.data_offset
                            + block_idx * stride as u64
                            + (c * block_size) as u64
                            + offset_in_block as u64;
                        if file_pos + take as u64 > self.data_offset + self.data_len {
                            return Ok(produced);
                        }
                        self.raw_buf.resize(take, 0);
                        self.file.seek(SeekFrom::Start(file_pos))?;
                        self.file.read_exact(&mut self.raw_buf)?;
                        // DSF stores DSD bits LSB-first per byte; reverse to MSB-first chronological order.
                        for &b in &self.raw_buf {
                            plane.push(b.reverse_bits());
                        }
                    }
                    produced += take;
                }
                self.pos_byte_per_ch += produced as u64;
                Ok(produced)
            }
            DsdContainer::Dff => {
                let total_bytes = to_read * ch;
                let file_pos = self.data_offset + self.pos_byte_per_ch * ch as u64;
                if file_pos >= self.data_offset + self.data_len {
                    return Ok(0);
                }
                let avail = (self.data_offset + self.data_len - file_pos) as usize;
                let read_bytes = total_bytes.min(avail) - (total_bytes.min(avail) % ch);
                if read_bytes == 0 {
                    return Ok(0);
                }
                self.raw_buf.resize(read_bytes, 0);
                self.file.seek(SeekFrom::Start(file_pos))?;
                self.file.read_exact(&mut self.raw_buf)?;

                let frames = read_bytes / ch;
                for frame in self.raw_buf.chunks_exact(ch) {
                    for (c, &b) in frame.iter().enumerate() {
                        out_planar[c].push(b);
                    }
                }
                self.pos_byte_per_ch += frames as u64;
                Ok(frames)
            }
        }
    }

    fn decode_native_dsd(
        &mut self,
        out_f64: &mut Vec<f64>,
        out_i32: &mut Vec<i32>,
    ) -> Result<usize, AudioError> {
        let ch = self.channels as usize;
        let bytes_needed = 1024;
        let mut planar = vec![Vec::with_capacity(bytes_needed); ch];
        let frames = self.read_msb_bytes_per_channel(bytes_needed, &mut planar)?;
        if frames == 0 {
            return Ok(0);
        }

        out_i32.reserve(frames * ch);
        out_f64.reserve(frames * ch);

        for f in 0..frames {
            for plane in planar.iter().take(ch) {
                let b = plane[f];
                out_i32.push(b as i32);
                let ones = b.count_ones() as f64;
                out_f64.push((ones - 4.0) * 0.25);
            }
        }
        Ok(frames)
    }

    fn decode_dop(
        &mut self,
        out_f64: &mut Vec<f64>,
        out_i32: &mut Vec<i32>,
    ) -> Result<usize, AudioError> {
        let ch = self.channels as usize;
        let bytes_needed = DOP_FRAMES_PER_CHUNK * 2;
        let mut planar = vec![Vec::with_capacity(bytes_needed); ch];
        let got_bytes = self.read_msb_bytes_per_channel(bytes_needed, &mut planar)?;
        let frames = got_bytes / 2;
        if frames == 0 {
            return Ok(0);
        }

        out_i32.reserve(frames * ch);
        out_f64.reserve(frames * ch);

        for f in 0..frames {
            let marker: u32 = if self.dop_phase { 0xFA } else { 0x05 };
            self.dop_phase = !self.dop_phase;

            for plane in planar.iter().take(ch) {
                let hi = plane[f * 2] as u32;
                let lo = plane[f * 2 + 1] as u32;
                let word24 = (marker << 16) | (hi << 8) | lo;
                let signed = if (word24 & 0x0080_0000) != 0 {
                    (word24 | 0xFF00_0000) as i32
                } else {
                    word24 as i32
                };
                out_i32.push(signed);
                out_f64.push((signed as f64) / 8_388_608.0);
            }
        }

        Ok(frames)
    }

    fn decode_pcm(
        &mut self,
        out_f64: &mut Vec<f64>,
        out_i32: &mut Vec<i32>,
    ) -> Result<usize, AudioError> {
        let ch = self.channels as usize;
        let bytes_per_frame = self.decimator.bytes_per_pcm_frame().max(1);
        let bytes_needed = PCM_FRAMES_PER_CHUNK * bytes_per_frame;
        let mut planar = vec![Vec::with_capacity(bytes_needed); ch];
        let got_bytes = self.read_msb_bytes_per_channel(bytes_needed, &mut planar)?;
        let frames = got_bytes / bytes_per_frame;
        if frames == 0 {
            return Ok(0);
        }

        out_f64.reserve(frames * ch);
        out_i32.reserve(frames * ch);

        for f in 0..frames {
            let start = f * bytes_per_frame;
            let end = start + bytes_per_frame;
            for (c, plane) in planar.iter().enumerate().take(ch) {
                let clamped = self.decimator.process_frame_channel(c, &plane[start..end]);
                out_f64.push(clamped);
                let s24 = (clamped * 8_388_607.0)
                    .round()
                    .clamp(-8_388_608.0, 8_388_607.0) as i32;
                out_i32.push(s24);
            }
        }

        Ok(frames)
    }

    /// Returns the original native DSD bit rate in Hz (e.g. `2_822_400`).
    pub const fn dsd_rate(&self) -> u32 {
        self.dsd_rate
    }
}

impl AudioSourceDecoder for DsdDecoder {
    fn format(&self) -> &AudioFormat {
        &self.audio_format
    }

    fn decode_next(
        &mut self,
        out_f64: &mut Vec<f64>,
        out_i32: &mut Vec<i32>,
    ) -> Result<usize, AudioError> {
        out_f64.clear();
        out_i32.clear();
        match self.mode {
            DsdMode::DoP => self.decode_dop(out_f64, out_i32),
            DsdMode::NativeDsd => self.decode_native_dsd(out_f64, out_i32),
            DsdMode::Pcm => self.decode_pcm(out_f64, out_i32),
        }
    }

    fn seek(&mut self, frame: u64) -> Result<u64, AudioError> {
        let bytes_per_frame = match self.mode {
            DsdMode::DoP => 2u64,
            DsdMode::NativeDsd => 1u64,
            DsdMode::Pcm => self.decimator.bytes_per_pcm_frame().max(1) as u64,
        };
        let max_bytes = self.sample_count_per_ch / 8;
        let target_bytes = (frame * bytes_per_frame).min(max_bytes);
        self.pos_byte_per_ch = target_bytes;
        self.dop_phase = !frame.is_multiple_of(2);
        self.decimator.reset();
        Ok(target_bytes / bytes_per_frame)
    }

    fn is_dop(&self) -> bool {
        self.mode == DsdMode::DoP
    }

    fn is_native_dsd(&self) -> bool {
        self.mode == DsdMode::NativeDsd
    }
}

/// Parses Sony `.dsf` container headers (`DSD `, `fmt `, `data`).
fn parse_dsf(file: &mut File) -> Result<DsdHeader, AudioError> {
    let mut hdr = [0u8; 28];
    file.read_exact(&mut hdr)?;
    if &hdr[0..4] != b"DSD " {
        return Err(AudioError::Dsd("invalid DSF header".to_owned()));
    }
    let chunk_size = u64::from_le_bytes(hdr[4..12].try_into().unwrap_or([0; 8]));
    if chunk_size < 28 {
        return Err(AudioError::Dsd("invalid DSF chunk size".to_owned()));
    }

    let mut fmt_hdr = [0u8; 12];
    file.read_exact(&mut fmt_hdr)?;
    if &fmt_hdr[0..4] != b"fmt " {
        return Err(AudioError::Dsd("missing DSF fmt chunk".to_owned()));
    }
    let fmt_size = u64::from_le_bytes(fmt_hdr[4..12].try_into().unwrap_or([0; 8]));
    if fmt_size < 52 {
        return Err(AudioError::Dsd("invalid DSF fmt size".to_owned()));
    }
    let mut fmt_body = vec![0u8; (fmt_size - 12) as usize];
    file.read_exact(&mut fmt_body)?;
    let channels = u32::from_le_bytes(fmt_body[12..16].try_into().unwrap_or([0; 4])) as u16;
    let sample_rate = u32::from_le_bytes(fmt_body[16..20].try_into().unwrap_or([0; 4]));
    let sample_count = u64::from_le_bytes(fmt_body[24..32].try_into().unwrap_or([0; 8]));
    let block_size = u32::from_le_bytes(fmt_body[32..36].try_into().unwrap_or([0; 4])) as usize;
    if block_size == 0 {
        return Err(AudioError::Dsd("DSF block size cannot be zero".to_owned()));
    }

    let mut data_hdr = [0u8; 12];
    file.read_exact(&mut data_hdr)?;
    if &data_hdr[0..4] != b"data" {
        return Err(AudioError::Dsd("missing DSF data chunk".to_owned()));
    }
    let data_chunk_size = u64::from_le_bytes(data_hdr[4..12].try_into().unwrap_or([0; 8]));
    let data_len = data_chunk_size.saturating_sub(12);
    let data_offset = file.stream_position()?;

    Ok(DsdHeader {
        container: DsdContainer::Dsf { block_size },
        data_offset,
        data_len,
        dsd_rate: sample_rate,
        channels,
        sample_count_per_ch: sample_count,
        codec: CodecKind::Dsf,
    })
}

/// Parses Philips `.dff` (DSDIFF) container headers (`FRM8`, `PROP`, `FS  `, `CHNL`, `DSD `).
fn parse_dff(file: &mut File) -> Result<DsdHeader, AudioError> {
    let mut frm = [0u8; 16];
    file.read_exact(&mut frm)?;
    if &frm[0..4] != b"FRM8" || &frm[12..16] != b"DSD " {
        return Err(AudioError::Dsd("invalid DSDIFF header".to_owned()));
    }
    let form_size = u64::from_be_bytes(frm[4..12].try_into().unwrap_or([0; 8]));
    let end_pos = 12 + form_size;

    let mut dsd_rate = 0u32;
    let mut channels = 0u16;
    let mut data_offset = 0u64;
    let mut data_len = 0u64;

    while file.stream_position()? + 12 <= end_pos {
        let mut ch_hdr = [0u8; 12];
        file.read_exact(&mut ch_hdr)?;
        let id = &ch_hdr[0..4];
        let size = u64::from_be_bytes(ch_hdr[4..12].try_into().unwrap_or([0; 8]));
        let body_start = file.stream_position()?;
        let next_pos = body_start + size + (size & 1);

        match id {
            b"PROP" => {
                let mut prop_type = [0u8; 4];
                file.read_exact(&mut prop_type)?;
                if &prop_type == b"SND " {
                    while file.stream_position()? + 12 <= body_start + size {
                        let mut sub_hdr = [0u8; 12];
                        file.read_exact(&mut sub_hdr)?;
                        let sub_id = &sub_hdr[0..4];
                        let sub_size =
                            u64::from_be_bytes(sub_hdr[4..12].try_into().unwrap_or([0; 8]));
                        let sub_start = file.stream_position()?;
                        match sub_id {
                            b"FS  " if sub_size >= 4 => {
                                let mut buf = [0u8; 4];
                                file.read_exact(&mut buf)?;
                                dsd_rate = u32::from_be_bytes(buf);
                            }
                            b"CHNL" if sub_size >= 2 => {
                                let mut buf = [0u8; 2];
                                file.read_exact(&mut buf)?;
                                channels = u16::from_be_bytes(buf);
                            }
                            _ => {}
                        }
                        file.seek(SeekFrom::Start(sub_start + sub_size + (sub_size & 1)))?;
                    }
                }
            }
            b"DSD " => {
                data_offset = body_start;
                data_len = size;
            }
            _ => {}
        }
        file.seek(SeekFrom::Start(next_pos))?;
    }

    if data_len == 0 || dsd_rate == 0 || channels == 0 {
        return Err(AudioError::Dsd("incomplete DSDIFF metadata".to_owned()));
    }
    let sample_count_per_ch = (data_len / channels as u64) * 8;

    Ok(DsdHeader {
        container: DsdContainer::Dff,
        data_offset,
        data_len,
        dsd_rate,
        channels,
        sample_count_per_ch,
        codec: CodecKind::Dff,
    })
}
