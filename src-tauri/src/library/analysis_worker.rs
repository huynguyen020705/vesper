//! Background EBU R128 loudness (LUFS / ReplayGain 2.0 / True Peak dBTP) and
//! TT Dynamic Range (`DR`) meter analyzer worker.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use ebur128::{EbuR128, Mode};

use crate::audio::decoder::open_decoder;
use crate::audio::types::{DsdMode, TrackRequest};
use crate::library::db::LibraryDb;
use crate::library::{AnalysisProgress, LibraryError};

/// Computed loudness & dynamic range metrics for a single track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackAnalysis {
    pub lufs: f64,
    pub replay_gain_track_db: f64,
    pub true_peak_dbtp: f64,
    pub dr_score: u8,
}

/// Computes EBU R128 Integrated Loudness, True Peak (dBTP), ReplayGain 2.0,
/// and TT Dynamic Range (`DR`) score over interleaved `f64` PCM samples.
pub fn compute_loudness_and_dr_pcm(
    sample_rate: u32,
    channels: u16,
    samples_f64: &[f64],
) -> Result<TrackAnalysis, LibraryError> {
    let ch = channels.max(1) as usize;
    let sr = sample_rate.max(8_000);
    let mut ebu = EbuR128::new(ch as u32, sr, Mode::I | Mode::TRUE_PEAK)
        .map_err(|e| LibraryError::Metadata(format!("ebur128 init failed: {e}")))?;

    ebu.add_frames_f64(samples_f64)
        .map_err(|e| LibraryError::Metadata(format!("ebur128 add_frames failed: {e}")))?;

    let lufs = ebu.loudness_global().unwrap_or(-18.0);
    let safe_lufs = if lufs.is_finite() { lufs } else { -70.0 };
    let replay_gain_track_db = (-18.0 - safe_lufs).clamp(-30.0, 20.0);

    let mut max_tp = 0.0f64;
    for c in 0..ch as u32 {
        if let Ok(tp) = ebu.true_peak(c) {
            max_tp = max_tp.max(tp);
        }
    }
    let true_peak_dbtp = if max_tp > 1e-12 {
        20.0 * max_tp.log10()
    } else {
        -120.0
    };

    let dr_score = compute_tt_dr_score(sr as usize, ch, samples_f64);

    Ok(TrackAnalysis {
        lufs: safe_lufs,
        replay_gain_track_db,
        true_peak_dbtp,
        dr_score,
    })
}

/// Computes the TT Dynamic Range (`DR`) integer score using 3-second RMS blocks
/// (top-20% RMS mean vs 2nd-highest sample peak per channel, averaged across channels).
fn compute_tt_dr_score(sample_rate: usize, channels: usize, samples: &[f64]) -> u8 {
    let total_frames = samples.len() / channels.max(1);
    if total_frames == 0 {
        return 1;
    }
    let block_frames = (sample_rate * 3).min(total_frames).max(1);
    let num_blocks = total_frames.div_ceil(block_frames);

    let mut channel_drs = Vec::with_capacity(channels);
    for c in 0..channels {
        let mut rms_blocks = Vec::with_capacity(num_blocks);
        let mut peaks = Vec::with_capacity(num_blocks);

        for b in 0..num_blocks {
            let start = b * block_frames;
            let end = (start + block_frames).min(total_frames);
            if end <= start {
                continue;
            }
            let mut sum_sq = 0.0f64;
            let mut blk_peak = 0.0f64;
            for f in start..end {
                let s = samples[f * channels + c].abs();
                sum_sq += s * s;
                if s > blk_peak {
                    blk_peak = s;
                }
            }
            let rms = (sum_sq / (end - start) as f64).sqrt();
            rms_blocks.push(rms);
            peaks.push(blk_peak);
        }

        if rms_blocks.is_empty() {
            continue;
        }
        rms_blocks.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        let top_count = (rms_blocks.len() / 5).max(1);
        let rms_mean_sq = rms_blocks[..top_count]
            .iter()
            .map(|r| r * r)
            .sum::<f64>()
            / top_count as f64;
        // Standard TT DR factor uses sqrt(2) * RMS for sine-wave crest normalization.
        let rms_top_db = if rms_mean_sq > 1e-18 {
            20.0 * (rms_mean_sq.sqrt() * std::f64::consts::SQRT_2).log10()
        } else {
            -120.0
        };

        peaks.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        let ref_peak = if peaks.len() >= 2 { peaks[1] } else { peaks[0] };
        let peak_db = if ref_peak > 1e-12 {
            20.0 * ref_peak.log10()
        } else {
            -120.0
        };

        let dr = (peak_db - rms_top_db).round().clamp(1.0, 30.0);
        channel_drs.push(dr);
    }

    if channel_drs.is_empty() {
        return 1;
    }
    let avg = channel_drs.iter().sum::<f64>() / channel_drs.len() as f64;
    avg.round().clamp(1.0, 30.0) as u8
}

/// Decodes an audio track (using multi-stage PCM decimation for DSD) and computes R128 + DR metrics.
pub fn analyze_track_loudness_and_dr(req: &TrackRequest) -> Result<TrackAnalysis, LibraryError> {
    analyze_track_loudness_and_dr_with_cancel(req, None)
}

/// Cancellable variant of [`analyze_track_loudness_and_dr`] that checks `cancel` inside the
/// decode loop so cancelling mid-track aborts promptly on long Hi-Res files.
pub fn analyze_track_loudness_and_dr_with_cancel(
    req: &TrackRequest,
    cancel: Option<&AtomicBool>,
) -> Result<TrackAnalysis, LibraryError> {
    if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        return Err(LibraryError::AnalysisCancelled);
    }
    let mut dec = open_decoder(req, DsdMode::Pcm)
        .map_err(|e| LibraryError::Metadata(format!("decoder open failed: {e}")))?;
    let fmt = dec.format().clone();
    let ch = fmt.channels.max(1) as u32;
    let sr = fmt.sample_rate.max(8_000);

    let mut ebu = EbuR128::new(ch, sr, Mode::I | Mode::TRUE_PEAK)
        .map_err(|e| LibraryError::Metadata(format!("ebur128 init failed: {e}")))?;

    let block_frames = (sr as usize * 3).max(1);
    let mut f64_buf = Vec::with_capacity(4096);
    let mut i32_buf = Vec::with_capacity(4096);

    let mut rms_blocks = vec![Vec::<f64>::new(); ch as usize];
    let mut peak_blocks = vec![Vec::<f64>::new(); ch as usize];
    let mut sum_sq = vec![0.0f64; ch as usize];
    let mut blk_peak = vec![0.0f64; ch as usize];
    let mut blk_count = 0usize;

    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(LibraryError::AnalysisCancelled);
        }
        let frames = dec
            .decode_next(&mut f64_buf, &mut i32_buf)
            .map_err(|e| LibraryError::Metadata(format!("decode failed: {e}")))?;
        if frames == 0 {
            break;
        }
        let _ = ebu.add_frames_f64(&f64_buf);
        for frame in f64_buf.chunks_exact(ch as usize) {
            for (c, &v) in frame.iter().enumerate() {
                let a = v.abs();
                sum_sq[c] += a * a;
                if a > blk_peak[c] {
                    blk_peak[c] = a;
                }
            }
            blk_count += 1;
            if blk_count == block_frames {
                for c in 0..ch as usize {
                    rms_blocks[c].push((sum_sq[c] / block_frames as f64).sqrt());
                    peak_blocks[c].push(blk_peak[c]);
                    sum_sq[c] = 0.0;
                    blk_peak[c] = 0.0;
                }
                blk_count = 0;
            }
        }
    }

    if blk_count > 0 {
        for c in 0..ch as usize {
            rms_blocks[c].push((sum_sq[c] / blk_count as f64).sqrt());
            peak_blocks[c].push(blk_peak[c]);
        }
    }

    let lufs = ebu.loudness_global().unwrap_or(-18.0);
    let safe_lufs = if lufs.is_finite() { lufs } else { -70.0 };
    let replay_gain_track_db = (-18.0 - safe_lufs).clamp(-30.0, 20.0);

    let mut max_tp = 0.0f64;
    for c in 0..ch {
        if let Ok(tp) = ebu.true_peak(c) {
            max_tp = max_tp.max(tp);
        }
    }
    let true_peak_dbtp = if max_tp > 1e-12 {
        20.0 * max_tp.log10()
    } else {
        -120.0
    };

    let mut ch_drs = Vec::with_capacity(ch as usize);
    for c in 0..ch as usize {
        if rms_blocks[c].is_empty() {
            continue;
        }
        rms_blocks[c].sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        let top = (rms_blocks[c].len() / 5).max(1);
        let rms_mean_sq =
            rms_blocks[c][..top].iter().map(|r| r * r).sum::<f64>() / top as f64;
        let rms_top_db = if rms_mean_sq > 1e-18 {
            20.0 * (rms_mean_sq.sqrt() * std::f64::consts::SQRT_2).log10()
        } else {
            -120.0
        };
        peak_blocks[c].sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        let ref_peak = if peak_blocks[c].len() >= 2 {
            peak_blocks[c][1]
        } else {
            peak_blocks[c][0]
        };
        let peak_db = if ref_peak > 1e-12 {
            20.0 * ref_peak.log10()
        } else {
            -120.0
        };
        ch_drs.push((peak_db - rms_top_db).round().clamp(1.0, 30.0));
    }

    let dr_score = if ch_drs.is_empty() {
        1
    } else {
        (ch_drs.iter().sum::<f64>() / ch_drs.len() as f64)
            .round()
            .clamp(1.0, 30.0) as u8
    };

    Ok(TrackAnalysis {
        lufs: safe_lufs,
        replay_gain_track_db,
        true_peak_dbtp,
        dr_score,
    })
}

/// Spawns a cancellable bounded worker pool (2–4 threads) for unanalyzed (or all) tracks.
pub fn spawn_analysis_worker(
    db: Arc<LibraryDb>,
    is_running: Arc<AtomicBool>,
    cancel_flag: Arc<AtomicBool>,
    force: bool,
    on_progress: impl FnMut(AnalysisProgress) + Send + 'static,
) {
    if is_running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    cancel_flag.store(false, Ordering::Release);

    let _ = std::thread::Builder::new()
        .name("vesper-r128-dr".to_owned())
        .spawn(move || {
            let tracks = Arc::new(db.get_unanalyzed_tracks(force).unwrap_or_default());
            let total = tracks.len();
            let touched_albums = Arc::new(parking_lot::Mutex::new(BTreeSet::<(String, String)>::new()));
            let next_idx = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let completed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let progress_cb = Arc::new(parking_lot::Mutex::new(on_progress));

            if total > 0 {
                let num_workers = std::thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(2)
                    .clamp(2, 4)
                    .min(total);

                let mut handles = Vec::with_capacity(num_workers);
                for w_idx in 0..num_workers {
                    let tracks = Arc::clone(&tracks);
                    let db = Arc::clone(&db);
                    let cancel_flag = Arc::clone(&cancel_flag);
                    let touched = Arc::clone(&touched_albums);
                    let cursor = Arc::clone(&next_idx);
                    let done = Arc::clone(&completed);
                    let cb = Arc::clone(&progress_cb);

                    let handle = std::thread::Builder::new()
                        .name(format!("vesper-r128-w{w_idx}"))
                        .spawn(move || {
                            loop {
                                if cancel_flag.load(Ordering::Acquire) {
                                    break;
                                }
                                let idx = cursor.fetch_add(1, Ordering::Relaxed);
                                let Some(t) = tracks.get(idx) else {
                                    break;
                                };
                                let req = TrackRequest {
                                    path: std::path::PathBuf::from(&t.path),
                                    start_frame: t.cue_start_frame,
                                    end_frame: t.cue_end_frame,
                                    replay_gain_track_db: t.replay_gain_track_db,
                                    replay_gain_album_db: t.replay_gain_album_db,
                                    replay_gain_peak: t.replay_gain_peak,
                                    iso_area: t.iso_area.clone(),
                                    iso_track_index: t.iso_track_index,
                                    iso_start_lsn: t.iso_start_lsn,
                                    iso_end_lsn: t.iso_end_lsn,
                                };
                                match analyze_track_loudness_and_dr_with_cancel(
                                    &req,
                                    Some(&cancel_flag),
                                ) {
                                    Ok(res) => {
                                        let _ = db.update_track_analysis(
                                            t.id,
                                            res.replay_gain_track_db,
                                            res.true_peak_dbtp,
                                            res.dr_score,
                                        );
                                        touched
                                            .lock()
                                            .insert((t.album.clone(), t.album_artist.clone()));
                                    }
                                    Err(LibraryError::AnalysisCancelled) => break,
                                    Err(_) => {}
                                }
                                let analyzed = done.fetch_add(1, Ordering::Relaxed) + 1;
                                (cb.lock())(AnalysisProgress {
                                    analyzed,
                                    total,
                                    current_title: t.title.clone(),
                                    running: true,
                                });
                            }
                        });
                    if let Ok(h) = handle {
                        handles.push(h);
                    }
                }
                for h in handles {
                    let _ = h.join();
                }
            }

            let albums: Vec<(String, String)> = touched_albums.lock().iter().cloned().collect();
            for (album, artist) in albums {
                let _ = db.update_album_analysis(&album, &artist);
            }

            is_running.store(false, Ordering::Release);
            let final_done = completed.load(Ordering::Relaxed);
            (progress_cb.lock())(AnalysisProgress {
                analyzed: if cancel_flag.load(Ordering::Acquire) {
                    final_done
                } else {
                    total
                },
                total,
                current_title: String::new(),
                running: false,
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyze_track_aborts_immediately_when_cancelled() {
        let cancel = AtomicBool::new(true);
        let req = TrackRequest::from_path(std::path::Path::new("nonexistent.flac"));
        let res = analyze_track_loudness_and_dr_with_cancel(&req, Some(&cancel));
        assert!(matches!(res, Err(LibraryError::AnalysisCancelled)));
    }
}
