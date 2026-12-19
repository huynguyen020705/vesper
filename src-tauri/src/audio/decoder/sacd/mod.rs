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
            for (i, title_slot) in track_titles.iter_mut().enumerate().take(track_count) {
                let p = off + 8 + i * 32;
                if p + 32 <= header.len() {
                    *title_slot = read_ascii_trimmed(&header[p..p + 32]);
                }
            }
            off += 8 + track_count * 32;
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
        })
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
        let raw = read_sectors(&mut self.file, self.sector_fmt, self.cur_lsn, take)?;
        self.cur_lsn += take;
        let frame_bytes = (raw.len() / self.source_channels).max(1);
        self.pending_dsd =
            decode_sacd_frame(&raw, self.source_channels, frame_bytes, self.is_dst)?;
        self.pending_pos = 0;
        Ok(!self.pending_dsd.is_empty() && !self.pending_dsd[0].is_empty())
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

        let avail = self
            .pending_dsd
            .first()
            .map(|v| v.len().saturating_sub(self.pending_pos))
            .unwrap_or(0);
        if avail == 0 && !self.refill_pending()? {
            return Ok(0);
        }
        let avail = self.pending_dsd[0].len().saturating_sub(self.pending_pos);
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
                let bppf = self.decimator.bytes_per_pcm_frame().max(1);
                let frames = (avail / bppf).min(256);
                if frames == 0 {
                    return Ok(0);
                }
                let mut ch_samples = vec![0.0f64; src_ch];
                for f in 0..frames {
                    let start = self.pending_pos + f * bppf;
                    let end = start + bppf;
                    for (c, sample_slot) in ch_samples.iter_mut().enumerate().take(src_ch) {
                        *sample_slot = self
                            .decimator
                            .process_frame_channel(c, &self.pending_dsd[c][start..end]);
                    }
                    if src_ch > 2 && self.output_channels == 2 {
                        let st = downmix_frame_to_stereo(&ch_samples);
                        for y in st {
                            out_f64.push(y);
                            let s24 = (y * 8_388_607.0)
                                .round()
                                .clamp(-8_388_608.0, 8_388_607.0) as i32;
                            out_i32.push(s24);
                        }
                    } else {
                        for &y in &ch_samples {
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
