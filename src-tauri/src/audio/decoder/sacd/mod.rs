//! Pure-Rust SACD ISO (`.iso`) disc image reader and virtual-track decoder.
//!
//! Supports both **2048-byte** (standard ISO) and **2064-byte** (raw sector) images,
//! reads `SACDMTOC` at LSN 510, parses Stereo (`SACDTwoCh`) & Multichannel (`SACDMulCh`)
//! Area TOCs, `SACDTRL1`/`SACDTRL2` track ranges, and `SACDTTxt` metadata.

pub mod downmix;
pub mod dst;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::audio::decoder::dsd::decimator::MultiStageDsdDecimator;
use crate::audio::decoder::sacd::downmix::downmix_frame_to_stereo;
use crate::audio::decoder::sacd::dst::decode_sacd_frame;
use crate::audio::decoder::AudioSourceDecoder;
use crate::audio::types::{AudioError, AudioFormat, CodecKind, DsdMode, DsdPcmConfig, TrackRequest};

const SACD_LSN_MTOC: u32 = 510;
const SACD_DSD64_RATE: u32 = 2_822_400;
const SACD_FRAME_RATE_HZ: u64 = 75;
const SACD_FRAME_BYTES_PER_CH: usize = (SACD_DSD64_RATE as usize / 8) / 75; // 4704 bytes/ch/frame
const SECTOR_DATA_2048: usize = 2048;
const SECTOR_RAW_2064: usize = 2064;
const SECTOR_RAW_PREFIX: usize = 12;

/// Metadata for a single virtual track discovered inside an SACD `.iso`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SacdTrackInfo {
    pub area: String, // "stereo" or "multichannel"
    pub track_index: u32,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub year: Option<u32>,
    pub channels: u16,
    pub start_lsn: u32,
    pub end_lsn: u32,
    pub duration_ms: u64,
    pub dsd_rate: u32,
    pub is_dst: bool,
}

#[derive(Debug, Clone, Copy)]
enum SectorFormat {
    Iso2048,
    Raw2064,
}

impl SectorFormat {
    const fn stride(self) -> u64 {
        match self {
            Self::Iso2048 => SECTOR_DATA_2048 as u64,
            Self::Raw2064 => SECTOR_RAW_2064 as u64,
        }
    }

    const fn prefix(self) -> u64 {
        match self {
            Self::Iso2048 => 0,
            Self::Raw2064 => SECTOR_RAW_PREFIX as u64,
        }
    }
}

fn detect_sector_format(file: &mut File) -> Result<SectorFormat, AudioError> {
    let mut magic = [0u8; 8];
    // Try standard 2048-byte ISO sector @ LSN 510 first.
    if file
        .seek(SeekFrom::Start(SACD_LSN_MTOC as u64 * SECTOR_DATA_2048 as u64))
        .is_ok()
        && file.read_exact(&mut magic).is_ok()
        && &magic == b"SACDMTOC"
    {
        return Ok(SectorFormat::Iso2048);
    }
    // Try raw 2064-byte sector (12-byte header + 2048-byte payload + 4-byte EDC).
    if file
        .seek(SeekFrom::Start(
            SACD_LSN_MTOC as u64 * SECTOR_RAW_2064 as u64 + SECTOR_RAW_PREFIX as u64,
        ))
        .is_ok()
        && file.read_exact(&mut magic).is_ok()
        && &magic == b"SACDMTOC"
    {
        return Ok(SectorFormat::Raw2064);
    }
    Err(AudioError::Dsd("not a valid SACD ISO image (missing SACDMTOC)".to_owned()))
}

fn read_sectors(
    file: &mut File,
    fmt: SectorFormat,
    start_lsn: u32,
    count: u32,
) -> Result<Vec<u8>, AudioError> {
    let mut out = Vec::with_capacity(count as usize * SECTOR_DATA_2048);
    let mut buf = [0u8; SECTOR_DATA_2048];
    for i in 0..count {
        let offset = (start_lsn as u64 + i as u64) * fmt.stride() + fmt.prefix();
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut buf)?;
        out.extend_from_slice(&buf);
    }
    Ok(out)
}

fn read_ascii_trimmed(slice: &[u8]) -> String {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).trim().to_owned()
}

/// Strictly validates and extracts audio (`data_type == 2`) payload bytes from a
/// 2048-byte Scarlet Book SACD audio sector.
///
/// Returns `true` and appends audio packet bytes to `out` only when the sector header
/// strictly conforms to the Scarlet Book layout (prevents false positives on raw/synthetic
/// sectors filled with `0x69`).
fn extract_scarlet_book_sector_audio(sector: &[u8], is_dst: bool, out: &mut Vec<u8>) -> bool {
    if sector.len() != SECTOR_DATA_2048 {
        return false;
    }
    let b0 = sector[0];
    // Bit 6 is reserved (must be 0).
    if (b0 & 0x40) != 0 {
        return false;
    }
    let packet_info_count = ((b0 >> 3) & 0x07) as usize;
    let frame_info_count = (b0 & 0x07) as usize;
    if packet_info_count == 0 {
        return false;
    }
    let frame_info_len = if is_dst { 4 } else { 3 };
    let header_len = 1 + packet_info_count * 2 + frame_info_count * frame_info_len;
    if header_len >= sector.len() {
        return false;
    }

    let mut total_pkt_len = 0usize;
    let mut audio_pkt_count = 0usize;
    let mut packets = [(0u8, 0usize); 7];
    for (i, slot) in packets.iter_mut().enumerate().take(packet_info_count) {
        let p = 1 + i * 2;
        let word = u16::from_be_bytes([sector[p], sector[p + 1]]);
        let reserved = (word >> 14) & 0x01;
        if reserved != 0 {
            return false;
        }
        let data_type = ((word >> 11) & 0x07) as u8;
        let pkt_len = (word & 0x07FF) as usize;
        if !matches!(data_type, 2 | 3 | 7) {
            return false;
        }
        if data_type == 2 {
            if pkt_len == 0 {
                return false;
            }
            audio_pkt_count += 1;
        }
        total_pkt_len = total_pkt_len.saturating_add(pkt_len);
        *slot = (data_type, pkt_len);
    }

    if audio_pkt_count == 0 || header_len + total_pkt_len > sector.len() {
        return false;
    }

    let mut cursor = header_len;
    for &(data_type, pkt_len) in packets.iter().take(packet_info_count) {
        let end = cursor + pkt_len;
        if end > sector.len() {
            return false;
        }
        if data_type == 2 {
            out.extend_from_slice(&sector[cursor..end]);
        }
        cursor = end;
    }
    true
}

/// Parses a `SACDTTxt` block using either the standard Scarlet Book `u16` BE offset table
/// or the simplified 32-byte fixed-slot layout.
fn parse_sacdttxt_titles(block: &[u8], track_count: usize) -> Option<Vec<String>> {
    if track_count == 0 || block.len() < 8 {
        return None;
    }
    let table_end = 8 + track_count * 2;
    if block.len() >= table_end {
        let mut ptrs = Vec::with_capacity(track_count);
        let mut valid_ptrs = true;
        let mut any_nonzero = false;
        for i in 0..track_count {
            let p = 8 + i * 2;
            let ptr = u16::from_be_bytes([block[p], block[p + 1]]) as usize;
            if ptr == 0 {
                ptrs.push(0);
            } else if ptr >= table_end && ptr < block.len() {
                any_nonzero = true;
                ptrs.push(ptr);
            } else {
                valid_ptrs = false;
                break;
            }
        }
        if valid_ptrs && any_nonzero {
            let mut titles = Vec::with_capacity(track_count);
            let mut all_printable = true;
            for ptr in ptrs {
                if ptr == 0 {
                    titles.push(String::new());
                    continue;
                }
                let mut start = ptr;
                // Optional Scarlet Book item header: [type=0x01, 0x00, text..., 0x00]
                if start + 2 < block.len() && block[start] == 0x01 && block[start + 1] == 0x00 {
                    start += 2;
                }
                let slice = &block[start..];
                let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
                let bytes = &slice[..end];
                if bytes.is_empty() || bytes.iter().any(|&b| b < 0x20 && b != b'\t') {
                    all_printable = false;
                    break;
                }
                titles.push(String::from_utf8_lossy(bytes).trim().to_owned());
            }
            if all_printable && titles.iter().any(|t| !t.is_empty()) {
                return Some(titles);
            }
        }
    }
    None
}

/// Parses virtual tracks from a SACD `.iso` file (prefers Stereo area, falls back to Multichannel).
pub fn parse_sacd_iso_tracks(path: &Path) -> Result<Vec<SacdTrackInfo>, AudioError> {
    let mut file = File::open(path)?;
    let fmt = detect_sector_format(&mut file)?;
    let mtoc = read_sectors(&mut file, fmt, SACD_LSN_MTOC, 1)?;
    if &mtoc[0..8] != b"SACDMTOC" {
        return Err(AudioError::Dsd("corrupt SACDMTOC".to_owned()));
    }

    let album_fallback = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("SACD Album")
        .to_owned();
    let album = read_ascii_trimmed(&mtoc[16..80]);
    let album = if album.is_empty() { album_fallback } else { album };
    let artist = read_ascii_trimmed(&mtoc[80..144]);
    let album_artist = if artist.is_empty() {
        "Unknown Artist".to_owned()
    } else {
        artist
    };
    let year_raw = u16::from_be_bytes([mtoc[144], mtoc[145]]);
    let year = (1900..=2100).contains(&year_raw).then_some(year_raw as u32);

    let two_ch_lsn = u32::from_be_bytes(mtoc[200..204].try_into().unwrap_or([0; 4]));
    let mul_ch_lsn = u32::from_be_bytes(mtoc[204..208].try_into().unwrap_or([0; 4]));

    let mut tracks = Vec::new();
    if two_ch_lsn > 0 {
        tracks.extend(parse_area_toc(
            &mut file,
            fmt,
            two_ch_lsn,
            "stereo",
            &album,
            &album_artist,
            year,
        )?);
    }
    if mul_ch_lsn > 0 {
        tracks.extend(parse_area_toc(
            &mut file,
            fmt,
            mul_ch_lsn,
            "multichannel",
            &album,
            &album_artist,
            year,
        )?);
    }
    Ok(tracks)
}

#[allow(clippy::too_many_arguments)]
fn parse_area_toc(
    file: &mut File,
    fmt: SectorFormat,
    area_lsn: u32,
    area_label: &str,
    album: &str,
    album_artist: &str,
    year: Option<u32>,
) -> Result<Vec<SacdTrackInfo>, AudioError> {
    let header = read_sectors(file, fmt, area_lsn, 2)?;
    if &header[0..8] != b"SACDTwoC" && &header[0..8] != b"SACDMulC" && &header[0..8] != b"TWOCHTOC" && &header[0..8] != b"MULCHTOC" {
        return Ok(Vec::new());
    }

    let track_count = header[71] as usize;
    let channels = (header[68] as u16).max(if area_label == "stereo" { 2 } else { 6 });
    let frame_format = header[69];
    let is_dst = frame_format == 0;
    let dsd_rate = SACD_DSD64_RATE;

    // Parse simplified/standard SACDTRL1 + SACDTRL2 tables inside area TOC bytes.
    let mut track_titles: Vec<String> = vec![String::new(); track_count];
    let mut start_lsns = vec![0u32; track_count];
    let mut lengths = vec![0u32; track_count];
    let mut durations_ms = vec![0u64; track_count];

    let mut off = 128usize;
    while off + 8 <= header.len() {
        let sig = &header[off..off + 8];
        if sig == b"SACDTRL1" {
            for (i, slot) in start_lsns.iter_mut().enumerate().take(track_count) {
                let p = off + 8 + i * 4;
                if p + 4 <= header.len() {
                    *slot = u32::from_be_bytes(header[p..p + 4].try_into().unwrap_or([0; 4]));
                }
            }
            off += 8 + track_count * 4;
        } else if sig == b"SACDTRL2" {
            for i in 0..track_count {
                let p = off + 8 + i * 4;
                if p + 4 <= header.len() {
                    let len_sec = u32::from_be_bytes(header[p..p + 4].try_into().unwrap_or([0; 4]));
                    lengths[i] = len_sec;
                    let approx_bytes = len_sec as u64 * SECTOR_DATA_2048 as u64;
                    let bytes_per_sec = (dsd_rate as u64 / 8) * channels as u64;
                    durations_ms[i] = (approx_bytes * 1000)
                        .checked_div(bytes_per_sec)
                        .unwrap_or(0);
                }
            }
            off += 8 + track_count * 4;
        } else if sig == b"SACDTTxt" {
            if let Some(parsed_titles) = parse_sacdttxt_titles(&header[off..], track_count) {
                track_titles = parsed_titles;
                off += 8 + track_count * 2;
            } else {
                for (i, title_slot) in track_titles.iter_mut().enumerate().take(track_count) {
                    let p = off + 8 + i * 32;
                    if p + 32 <= header.len() {
                        *title_slot = read_ascii_trimmed(&header[p..p + 32]);
                    }
                }
                off += 8 + track_count * 32;
            }
        } else {
            off += 8;
        }
    }

    let mut out = Vec::with_capacity(track_count);
    for i in 0..track_count {
        let s_lsn = start_lsns[i];
        let e_lsn = s_lsn.saturating_add(lengths[i]);
        let title = if track_titles[i].is_empty() {
            format!("Track {:02}", i + 1)
        } else {
            track_titles[i].clone()
        };
        out.push(SacdTrackInfo {
            area: area_label.to_owned(),
            track_index: (i + 1) as u32,
            title,
            artist: album_artist.to_owned(),
            album: album.to_owned(),
            album_artist: album_artist.to_owned(),
            year,
            channels,
            start_lsn: s_lsn,
            end_lsn: e_lsn,
            duration_ms: durations_ms[i],
            dsd_rate,
            is_dst,
        });
    }
    Ok(out)
}

/// Real-time decoder for a single virtual track inside a SACD `.iso` disc image.
pub struct SacdIsoDecoder {
    file: File,
    sector_fmt: SectorFormat,
    start_lsn: u32,
    end_lsn: u32,
    cur_lsn: u32,
    source_channels: usize,
    output_channels: usize,
    is_dst: bool,
    mode: DsdMode,
    format: AudioFormat,
    dop_phase: bool,
    decimator: MultiStageDsdDecimator,
    pending_dsd: Vec<Vec<u8>>,
    pending_pos: usize,
    ch_samples: Vec<f64>,
    sector_audio_buf: Vec<u8>,
}

impl SacdIsoDecoder {
    /// Opens a virtual track inside an SACD `.iso` image.
    pub fn open_with_config(
        req: &TrackRequest,
        dsd_mode: DsdMode,
        dsd_pcm: DsdPcmConfig,
    ) -> Result<Self, AudioError> {
        let tracks = parse_sacd_iso_tracks(&req.path)?;
        if tracks.is_empty() {
            return Err(AudioError::Dsd(format!(
                "no playable SACD tracks found in '{}'",
                req.path.display()
            )));
        }

        let selected = tracks
            .iter()
            .find(|t| {
                req.iso_area.as_deref().is_none_or(|a| t.area == a)
                    && req.iso_track_index.is_none_or(|idx| t.track_index == idx)
            })
            .or_else(|| tracks.iter().find(|t| t.area == "stereo"))
            .unwrap_or(&tracks[0]);

        let start_lsn = req.iso_start_lsn.unwrap_or(selected.start_lsn);
        let end_lsn = req.iso_end_lsn.unwrap_or(selected.end_lsn);
        let mut file = File::open(&req.path)?;
        let sector_fmt = detect_sector_format(&mut file)?;

        let source_channels = selected.channels.max(1) as usize;
        // Multichannel areas downmix safely to stereo when outputting PCM.
        let output_channels = if dsd_mode == DsdMode::Pcm && source_channels > 2 {
            2
        } else {
            source_channels
        };

        let dsd_rate = selected.dsd_rate;
        let decimator = MultiStageDsdDecimator::new(dsd_rate, source_channels, dsd_pcm);
        let bppf = decimator.bytes_per_pcm_frame().max(1) as u64;
        let total_lsns = end_lsn.saturating_sub(start_lsn) as u64;
        let total_dsd_bytes_per_ch = (total_lsns * SECTOR_DATA_2048 as u64) / source_channels as u64;

        let (sample_rate, bit_depth, is_dop, is_native_dsd, total_frames) = match dsd_mode {
            DsdMode::DoP => (dsd_rate / 16, 24, true, false, Some(total_dsd_bytes_per_ch / 2)),
            DsdMode::NativeDsd => (dsd_rate / 8, 8, false, true, Some(total_dsd_bytes_per_ch)),
            DsdMode::Pcm => (
                decimator.output_sample_rate(),
                24,
                false,
                false,
                Some(total_dsd_bytes_per_ch / bppf),
            ),
        };

        let format = AudioFormat {
            codec: CodecKind::SacdIso,
            sample_rate,
            channels: output_channels as u16,
            bit_depth,
            total_frames,
            bitrate_kbps: Some((dsd_rate * source_channels as u32) / 1000),
            is_dop,
            is_native_dsd,
            dsd_rate: Some(dsd_rate),
        };

        let _ = SACD_FRAME_RATE_HZ;

        Ok(Self {
            file,
            sector_fmt,
            start_lsn,
            end_lsn,
            cur_lsn: start_lsn,
            source_channels,
            output_channels,
            is_dst: selected.is_dst,
            mode: dsd_mode,
            format,
            dop_phase: false,
            decimator,
            pending_dsd: Vec::new(),
            pending_pos: 0,
            ch_samples: vec![0.0; source_channels],
            sector_audio_buf: Vec::new(),
        })
    }

    fn compact_pending(&mut self) {
        if self.pending_pos == 0 {
            return;
        }
        let pos = self.pending_pos;
        for plane in &mut self.pending_dsd {
            if pos >= plane.len() {
                plane.clear();
            } else {
                plane.copy_within(pos.., 0);
                plane.truncate(plane.len() - pos);
            }
        }
        self.pending_pos = 0;
    }

    fn avail_pending_bytes(&self) -> usize {
        self.pending_dsd
            .first()
            .map(|v| v.len().saturating_sub(self.pending_pos))
            .unwrap_or(0)
    }

    fn refill_pending(&mut self) -> Result<bool, AudioError> {
        if self.cur_lsn >= self.end_lsn {
            return Ok(false);
        }
        let sectors_per_chunk =
            ((SACD_FRAME_BYTES_PER_CH * self.source_channels).div_ceil(SECTOR_DATA_2048)) as u32;
        let take = sectors_per_chunk.min(self.end_lsn - self.cur_lsn);
        if take == 0 {
            return Ok(false);
        }
        self.compact_pending();
        let raw = read_sectors(&mut self.file, self.sector_fmt, self.cur_lsn, take)?;
        self.cur_lsn += take;

        self.sector_audio_buf.clear();
        let mut framed_ok = false;
        for sector in raw.as_chunks::<SECTOR_DATA_2048>().0 {
            if extract_scarlet_book_sector_audio(sector, self.is_dst, &mut self.sector_audio_buf) {
                framed_ok = true;
            } else {
                // Keep raw sector bytes when not a Scarlet Book framed sector (e.g. synthetic test images).
                self.sector_audio_buf.extend_from_slice(sector);
            }
        }
        let payload: &[u8] = if framed_ok {
            &self.sector_audio_buf
        } else {
            &raw
        };
        let frame_bytes = (payload.len() / self.source_channels).max(1);
        let decoded = decode_sacd_frame(payload, self.source_channels, frame_bytes, self.is_dst)?;
        if decoded.is_empty() || decoded[0].is_empty() {
            return Ok(false);
        }
        if self.pending_dsd.len() != decoded.len() {
            self.pending_dsd = decoded;
        } else {
            for (dst, src) in self.pending_dsd.iter_mut().zip(decoded) {
                dst.extend_from_slice(&src);
            }
        }
        Ok(self.avail_pending_bytes() > 0)
    }
}

impl AudioSourceDecoder for SacdIsoDecoder {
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

        let needed_bytes = match self.mode {
            DsdMode::NativeDsd => 1,
            DsdMode::DoP => 2,
            DsdMode::Pcm => self.decimator.bytes_per_pcm_frame().max(1),
        };
        while self.avail_pending_bytes() < needed_bytes {
            if !self.refill_pending()? {
                return Ok(0);
            }
        }
        let avail = self.avail_pending_bytes();
        let src_ch = self.source_channels;

        match self.mode {
            DsdMode::NativeDsd => {
                let take = avail.min(1024);
                for f in 0..take {
                    for plane in self.pending_dsd.iter().take(src_ch) {
                        let b = plane[self.pending_pos + f];
                        out_i32.push(b as i32);
                        out_f64.push((b.count_ones() as f64 - 4.0) * 0.25);
                    }
                }
                self.pending_pos += take;
                Ok(take)
            }
            DsdMode::DoP => {
                let frames = (avail / 2).min(512);
                if frames == 0 {
                    return Ok(0);
                }
                for f in 0..frames {
                    let marker: u32 = if self.dop_phase { 0xFA } else { 0x05 };
                    self.dop_phase = !self.dop_phase;
                    for plane in self.pending_dsd.iter().take(src_ch) {
                        let hi = plane[self.pending_pos + f * 2] as u32;
                        let lo = plane[self.pending_pos + f * 2 + 1] as u32;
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
                self.pending_pos += frames * 2;
                Ok(frames)
            }
            DsdMode::Pcm => {
                let bppf = needed_bytes;
                let frames = (avail / bppf).min(256);
                if frames == 0 {
                    return Ok(0);
                }
                self.ch_samples.resize(src_ch, 0.0);
                for f in 0..frames {
                    let start = self.pending_pos + f * bppf;
                    let end = start + bppf;
                    for c in 0..src_ch {
                        self.ch_samples[c] = self
                            .decimator
                            .process_frame_channel(c, &self.pending_dsd[c][start..end]);
                    }
                    if src_ch > 2 && self.output_channels == 2 {
                        let st = downmix_frame_to_stereo(&self.ch_samples);
                        for y in st {
                            out_f64.push(y);
                            let s24 = (y * 8_388_607.0)
                                .round()
                                .clamp(-8_388_608.0, 8_388_607.0) as i32;
                            out_i32.push(s24);
                        }
                    } else {
                        for &y in &self.ch_samples {
                            out_f64.push(y);
                            let s24 = (y * 8_388_607.0)
                                .round()
                                .clamp(-8_388_608.0, 8_388_607.0) as i32;
                            out_i32.push(s24);
                        }
                    }
                }
                self.pending_pos += frames * bppf;
                Ok(frames)
            }
        }
    }

    fn seek(&mut self, frame: u64) -> Result<u64, AudioError> {
        let bppf = match self.mode {
            DsdMode::DoP => 2u64,
            DsdMode::NativeDsd => 1u64,
            DsdMode::Pcm => self.decimator.bytes_per_pcm_frame().max(1) as u64,
        };
        let byte_off = frame.saturating_mul(bppf).saturating_mul(self.source_channels as u64);
        let lsn_off = (byte_off / SECTOR_DATA_2048 as u64) as u32;
        self.cur_lsn = self.start_lsn.saturating_add(lsn_off).min(self.end_lsn);
        self.pending_dsd.clear();
        self.pending_pos = 0;
        self.dop_phase = !frame.is_multiple_of(2);
        self.decimator.reset();
        let landed_bytes = (self.cur_lsn - self.start_lsn) as u64 * SECTOR_DATA_2048 as u64;
        Ok(landed_bytes / (bppf * self.source_channels as u64))
    }

    fn is_dop(&self) -> bool {
        self.format.is_dop
    }

    fn is_native_dsd(&self) -> bool {
        self.format.is_native_dsd
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sacd_multichannel_carryover_decodes_full_track_without_premature_eof() {
        let iso_path =
            std::env::temp_dir().join(format!("vesper_sacd_6ch_carry_{}.iso", std::process::id()));
        // 30 audio sectors -> 30 * 2048 = 61_440 bytes total across 6 ch -> 10_240 bytes/ch.
        // Chunk size = ceil(4704*6 / 2048) = 14 sectors -> 28_672 / 6 = 4778 bytes/ch
        // At 88.2 kHz PCM (bppf = 4), 4778 % 4 == 2 carry-over bytes per chunk!
        let audio_sectors = 30usize;
        let total_sectors = 515 + audio_sectors;
        let mut img = vec![0u8; total_sectors * 2048];

        let mtoc = &mut img[510 * 2048..511 * 2048];
        mtoc[0..8].copy_from_slice(b"SACDMTOC");
        mtoc[16..26].copy_from_slice(b"CarryTest ");
        mtoc[80..90].copy_from_slice(b"Vesper Art");
        mtoc[204..208].copy_from_slice(&512u32.to_be_bytes()); // mul_ch_lsn

        let area = &mut img[512 * 2048..514 * 2048];
        area[0..8].copy_from_slice(b"SACDMulC");
        area[68] = 6; // 6 channels
        area[69] = 2; // uncompressed DSD
        area[71] = 1;
        let mut off = 128;
        area[off..off + 8].copy_from_slice(b"SACDTRL1");
        off += 8;
        area[off..off + 4].copy_from_slice(&515u32.to_be_bytes());
        off += 4;
        area[off..off + 8].copy_from_slice(b"SACDTRL2");
        off += 8;
        area[off..off + 4].copy_from_slice(&(audio_sectors as u32).to_be_bytes());
        img[515 * 2048..total_sectors * 2048].fill(0x69);
        std::fs::write(&iso_path, img).unwrap();

        let mut req = TrackRequest::from_path(&iso_path);
        req.iso_area = Some("multichannel".to_owned());
        req.iso_track_index = Some(1);
        let mut dec = SacdIsoDecoder::open_with_config(
            &req,
            DsdMode::Pcm,
            DsdPcmConfig {
                target_rate_hz: 88_200,
                lowpass_hz: 30_000,
                gain_db: 0.0,
            },
        )
        .expect("open 6ch SACD");

        let mut total_pcm_frames = 0usize;
        let mut f64_buf = Vec::new();
        let mut i32_buf = Vec::new();
        loop {
            let n = dec.decode_next(&mut f64_buf, &mut i32_buf).unwrap();
            if n == 0 {
                break;
            }
            total_pcm_frames += n;
        }
        let _ = std::fs::remove_file(&iso_path);

        // Two chunks of 14 sectors (4778 bytes/ch) + final chunk of 2 sectors (682 bytes/ch)
        // = 10_238 bytes/ch -> 2_559 PCM frames at bppf=4 (not truncated at first chunk ~1194).
        assert_eq!(total_pcm_frames, 2_559, "expected full track decode without premature EOF");
    }

    #[test]
    fn scarlet_book_sector_header_extraction_and_sacdttxt_offset_table() {
        // Build a valid 2048-byte Scarlet Book sector with 1 audio packet (data_type = 2) of 2040 bytes.
        let mut sector = vec![0xAAu8; SECTOR_DATA_2048];
        // b0: frame_start=0, packet_info_count=1 (<<3), frame_info_count=1 (3 bytes non-DST)
        sector[0] = (1 << 3) | 1;
        // packet_info: reserved=0, data_type=2 (audio), pkt_len=2040
        let pkt_info: u16 = (2 << 11) | 2040;
        sector[1..3].copy_from_slice(&pkt_info.to_be_bytes());
        // frame_info (3 bytes) at [3..6]
        sector[3..6].copy_from_slice(&[0xFF, 0xEE, 0xDD]);
        // payload starts at offset 6..2046
        sector[6..2046].fill(0x5A);

        let mut extracted = Vec::new();
        assert!(extract_scarlet_book_sector_audio(&sector, false, &mut extracted));
        assert_eq!(extracted.len(), 2040);
        assert!(extracted.iter().all(|&b| b == 0x5A));

        // Synthetic 0x69 sector must NOT be misclassified as Scarlet Book framing.
        let raw_69 = vec![0x69u8; SECTOR_DATA_2048];
        extracted.clear();
        assert!(!extract_scarlet_book_sector_audio(&raw_69, false, &mut extracted));

        // Build SACDTTxt block with u16 BE offset table for 2 tracks.
        let mut txt = Vec::new();
        txt.extend_from_slice(b"SACDTTxt");
        // Table length = 8 + 2*2 = 12 bytes
        let ptr1 = 12u16;
        let title1 = b"\x01\x00Opening Movement\0";
        let ptr2 = ptr1 + title1.len() as u16;
        let title2 = b"\x01\x00Finale\0";
        txt.extend_from_slice(&ptr1.to_be_bytes());
        txt.extend_from_slice(&ptr2.to_be_bytes());
        txt.extend_from_slice(title1);
        txt.extend_from_slice(title2);
        let parsed = parse_sacdttxt_titles(&txt, 2).expect("offset table parsed");
        assert_eq!(parsed, vec!["Opening Movement", "Finale"]);
    }
}
