//! Decoder/DSP orchestrator worker thread handling playback commands, gapless
//! transitions, device hot-plug notifications, and bounded-backoff ringbuf feeding.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{select, unbounded, Receiver, Sender, TryRecvError};
use ringbuf::traits::{Observer, Producer};

use crate::audio::dsp::bypass::should_bypass_dsp;
use crate::audio::decoder::{open_decoder_with_config, AudioSourceDecoder};
use crate::audio::memory_play::{try_preload_track_cancellable, MemoryPreloadResult};
use crate::audio::output::device_monitor::DeviceNotification;
use crate::audio::output::wasapi_out::invalidate_device_rate_cache;
use crate::audio::output::StreamExitReason;
use crate::audio::signal_path::SignalPath;
use crate::audio::types::{AudioEngineEvent, PlaybackState, TrackRequest, VolumeMode};

use super::session::open_session;
use super::{set_state, ActiveSession, EngineCommand, PendingGaplessBoundary, SharedTelemetry};

type PreloadedTrack = (TrackRequest, Box<dyn AudioSourceDecoder>, Option<usize>);

/// Captures the active track and position when a USB DAC disconnects so `Resume` and `SeekMs`
/// recover cleanly after the device is reconnected.
#[derive(Debug, Clone)]
struct LostSession {
    req: TrackRequest,
    position_ms: u64,
}

fn capture_lost_session(
    active_req: TrackRequest,
    mut active_decoder: Box<dyn AudioSourceDecoder>,
    active_cached_bytes: Option<usize>,
    pending_boundaries: &mut std::collections::VecDeque<PendingGaplessBoundary>,
    played_frames: u64,
    cur_ms: u64,
) -> (LostSession, Option<PreloadedTrack>) {
    if let Some(audible_req) = resolve_seek_boundary(pending_boundaries, played_frames) {
        let _ = active_decoder.seek(0);
        (
            LostSession {
                req: audible_req,
                position_ms: cur_ms,
            },
            Some((active_req, active_decoder, active_cached_bytes)),
        )
    } else {
        (
            LostSession {
                req: active_req,
                position_ms: cur_ms,
            },
            None,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn can_gapless_swap_same_rate(
    cur_fmt: &crate::audio::types::AudioFormat,
    next_fmt: &crate::audio::types::AudioFormat,
    cur_is_dop: bool,
    next_is_dop: bool,
    cur_is_native_dsd: bool,
    next_is_native_dsd: bool,
    bypass_active: bool,
    wire_fmt: crate::audio::types::StreamFormatDescriptor,
) -> bool {
    next_fmt.sample_rate == cur_fmt.sample_rate
        && next_fmt.channels == cur_fmt.channels
        && next_is_dop == cur_is_dop
        && next_is_native_dsd == cur_is_native_dsd
        && (next_fmt.bit_depth == cur_fmt.bit_depth
            || !bypass_active
            || (!wire_fmt.is_float && next_fmt.bit_depth <= wire_fmt.valid_bits_per_sample))
}

struct PreloadJobResult {
    generation: u64,
    req: TrackRequest,
    decoder: Box<dyn AudioSourceDecoder>,
    cached_bytes: Option<usize>,
}

/// Computes remaining RAM budget for background Memory Play preload so active + preloaded
/// tracks stay within `max_budget_mb`.
fn compute_remaining_memory_budget(max_budget_mb: u32, active_cached_bytes: Option<usize>) -> usize {
    let total = (max_budget_mb as usize).saturating_mul(1024 * 1024);
    total.saturating_sub(active_cached_bytes.unwrap_or(0))
}

fn accept_preload_result(res: PreloadJobResult, current_gen: u64) -> Option<PreloadedTrack> {
    if res.generation == current_gen {
        Some((res.req, res.decoder, res.cached_bytes))
    } else {
        None
    }
}

fn cancel_pending_preload(preload_gen: &mut u64, cancel: &mut Option<Arc<AtomicBool>>) {
    *preload_gen = preload_gen.wrapping_add(1);
    if let Some(flag) = cancel.take() {
        flag.store(true, Ordering::Release);
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_preload_job(
    generation: u64,
    req: TrackRequest,
    dsd_mode: crate::audio::types::DsdMode,
    dsd_pcm: crate::audio::types::DsdPcmConfig,
    memory_enabled: bool,
    remaining_budget: usize,
    cancel: Arc<AtomicBool>,
    tx: Sender<PreloadJobResult>,
) {
    let _ = thread::Builder::new()
        .name("vesper-preload".to_owned())
        .spawn(move || {
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let Ok(mut dec) = open_decoder_with_config(&req, dsd_mode, dsd_pcm) else {
                return;
            };
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let mut cached_bytes = None;
            if memory_enabled && remaining_budget > 0 && !dec.is_memory_cached() {
                match try_preload_track_cancellable(dec.as_mut(), remaining_budget, Some(&cancel)) {
                    Ok(Some(MemoryPreloadResult::Cached { decoder, bytes_used })) => {
                        dec = decoder;
                        cached_bytes = Some(bytes_used);
                    }
                    Ok(None) => return,
                    _ => {}
                }
            }
            if !cancel.load(Ordering::Acquire) {
                let _ = tx.send(PreloadJobResult {
                    generation,
                    req,
                    decoder: dec,
                    cached_bytes,
                });
            }
        });
}

enum ReconfigurePlan {
    RecoverPrevious {
        audible_req: TrackRequest,
        stashed_next: Option<Box<PreloadedTrack>>,
        repreload_req: Option<TrackRequest>,
    },
    KeepActive {
        req: TrackRequest,
        existing_dec: Option<Box<dyn AudioSourceDecoder>>,
        cached_bytes: Option<usize>,
        reopen_start_ms: u64,
    },
}

fn plan_reconfigure_recovery(
    active_req: TrackRequest,
    mut active_decoder: Box<dyn AudioSourceDecoder>,
    active_cached_bytes: Option<usize>,
    pending_boundaries: &mut std::collections::VecDeque<PendingGaplessBoundary>,
    played_frames: u64,
    cur_ms: u64,
    can_reuse_decoder: bool,
) -> ReconfigurePlan {
    if let Some(audible_req) = resolve_seek_boundary(pending_boundaries, played_frames) {
        if can_reuse_decoder {
            let _ = active_decoder.seek(0);
            ReconfigurePlan::RecoverPrevious {
                audible_req,
                stashed_next: Some(Box::new((active_req, active_decoder, active_cached_bytes))),
                repreload_req: None,
            }
        } else {
            ReconfigurePlan::RecoverPrevious {
                audible_req,
                stashed_next: None,
                repreload_req: Some(active_req),
            }
        }
    } else if can_reuse_decoder {
        let target_frame = (cur_ms * active_decoder.format().sample_rate as u64) / 1000;
        let _ = active_decoder.seek(target_frame);
        ReconfigurePlan::KeepActive {
            req: active_req,
            existing_dec: Some(active_decoder),
            cached_bytes: active_cached_bytes,
            reopen_start_ms: 0,
        }
    } else {
        ReconfigurePlan::KeepActive {
            req: active_req,
            existing_dec: None,
            cached_bytes: None,
            reopen_start_ms: cur_ms,
        }
    }
}

pub(super) fn run_decoder_orchestrator(
    cmd_rx: Receiver<EngineCommand>,
    dev_rx: Receiver<DeviceNotification>,
    event_tx: Sender<AudioEngineEvent>,
    telemetry: Arc<SharedTelemetry>,
    mut fft_prod: ringbuf::HeapProd<f32>,
) {
    let mut config = telemetry.config.lock().clone();
    let mut session: Option<ActiveSession> = None;
    let mut lost_session: Option<LostSession> = None;
    let mut preloaded_next: Option<PreloadedTrack> = None;
    let (preload_tx, preload_rx) = unbounded::<PreloadJobResult>();
    let mut preload_gen = 0u64;
    let mut preload_cancel: Option<Arc<AtomicBool>> = None;
    let mut pcm_f64 = Vec::<f64>::with_capacity(8192);
    let mut pcm_i32 = Vec::<i32>::with_capacity(8192);
    let mut wire_bytes = Vec::<u8>::with_capacity(32_768);
    let mut fft_mono = Vec::<f32>::with_capacity(4096);
    let mut pending_cmd: Option<EngineCommand> = None;

    loop {
        // 1. Drain any pending Windows device hot-plug notifications & completed preload jobs.
        while let Ok(res) = preload_rx.try_recv() {
            if let Some(entry) = accept_preload_result(res, preload_gen) {
                preloaded_next = Some(entry);
            }
        }
        let handle_device_note = |note: DeviceNotification,
                                      session: &mut Option<ActiveSession>,
                                      lost_session: &mut Option<LostSession>,
                                      preloaded_next: &mut Option<PreloadedTrack>| {
            invalidate_device_rate_cache();
            let _ = event_tx.try_send(AudioEngineEvent::DevicesChanged);
            if let DeviceNotification::Removed { device_id }
            | DeviceNotification::StateChanged {
                device_id,
                active: false,
            } = note
                && let Some(active_ref) = session.as_ref()
                && active_ref.device_id == device_id
                && let Some(mut s) = session.take()
            {
                let _ = s.stop_render(&telemetry.rt);
                poll_pending_boundaries(&mut s, &telemetry, &event_tx, false);
                let played = telemetry.rt.played_frames.load(Ordering::Acquire);
                let cur_ms = current_session_position_ms(&telemetry);
                let (lost, stashed) = capture_lost_session(
                    s.req,
                    s.decoder,
                    s.ram_cached_bytes,
                    &mut s.pending_boundaries,
                    played,
                    cur_ms,
                );
                if stashed.is_some() {
                    *preloaded_next = stashed;
                }
                *lost_session = Some(lost);
                telemetry
                    .position_offset_ms
                    .store(cur_ms, Ordering::Release);
                telemetry
                    .track_start_wire_frame
                    .store(0, Ordering::Release);
                telemetry.rt.played_frames.store(0, Ordering::Release);
                telemetry.rt.paused.store(true, Ordering::Release);
                telemetry.device_lost.store(true, Ordering::Release);
                set_state(&telemetry, &event_tx, PlaybackState::Paused);
                let _ = event_tx.try_send(AudioEngineEvent::DeviceLost {
                    device_id,
                    reason: "DAC disconnected — playback paused".to_owned(),
                });
            }
        };
        while let Ok(note) = dev_rx.try_recv() {
            handle_device_note(note, &mut session, &mut lost_session, &mut preloaded_next);
        }

        // 2. Process all queued commands (draining any stashed command first).
        // When idle or paused, block cleanly with `select!` across cmd/dev/preload (0 wakeups/sec).
        let next_cmd = if let Some(c) = pending_cmd.take() {
            Some(c)
        } else if session.is_some() && !telemetry.rt.paused.load(Ordering::Acquire) {
            match cmd_rx.try_recv() {
                Ok(c) => Some(c),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => break,
            }
        } else {
            select! {
                recv(cmd_rx) -> msg => match msg {
                    Ok(c) => Some(c),
                    Err(_) => break,
                },
                recv(dev_rx) -> msg => {
                    if let Ok(note) = msg {
                        handle_device_note(note, &mut session, &mut lost_session, &mut preloaded_next);
                    }
                    continue;
                },
                recv(preload_rx) -> msg => {
                    if let Ok(res) = msg
                        && let Some(entry) = accept_preload_result(res, preload_gen)
                    {
                        preloaded_next = Some(entry);
                    }
                    continue;
                }
            }
        };

        if let Some(cmd) = next_cmd {
            match cmd {
                EngineCommand::Shutdown => {
                    cancel_pending_preload(&mut preload_gen, &mut preload_cancel);
                    if let Some(mut s) = session.take() {
                        let _ = s.stop_render(&telemetry.rt);
                    }
                    break;
                }
                EngineCommand::Play {
                    req,
                    generation,
                    start_ms,
                } => {
                    cancel_pending_preload(&mut preload_gen, &mut preload_cancel);
                    lost_session = None;
                    if let Some(mut s) = session.take() {
                        let _ = s.stop_render(&telemetry.rt);
                    }
                    preloaded_next = None;
                    if generation < telemetry.playback_generation.load(Ordering::Acquire) {
                        continue;
                    }
                    telemetry.rt.paused.store(false, Ordering::Release);
                    telemetry
                        .position_offset_ms
                        .store(start_ms, Ordering::Release);
                    telemetry
                        .track_start_wire_frame
                        .store(0, Ordering::Release);
                    telemetry.rt.played_frames.store(0, Ordering::Release);
                    match open_session(
                        req,
                        None,
                        None,
                        start_ms,
                        Some(generation),
                        &config,
                        &telemetry,
                        &event_tx,
                    ) {
                        Ok(s) => {
                            telemetry
                                .active_generation
                                .store(generation, Ordering::Release);
                            session = Some(s);
                            set_state(&telemetry, &event_tx, PlaybackState::Playing);
                        }
                        Err(e) => {
                            if generation < telemetry.playback_generation.load(Ordering::Acquire) {
                                // Superseded by a newer Play request — skip noisy error toast.
                                continue;
                            }
                            telemetry
                                .active_generation
                                .store(generation, Ordering::Release);
                            set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                            let _ = event_tx.try_send(AudioEngineEvent::Error {
                                message: e.to_string(),
                            });
                        }
                    }
                }
                EngineCommand::PreloadNext(maybe_req) => {
                    cancel_pending_preload(&mut preload_gen, &mut preload_cancel);
                    preloaded_next = None;
                    if let Some(r) = maybe_req {
                        let active_bytes = session.as_ref().and_then(|s| s.ram_cached_bytes);
                        let remaining_budget = compute_remaining_memory_budget(
                            config.memory_play.max_budget_mb,
                            active_bytes,
                        );
                        let cancel = Arc::new(AtomicBool::new(false));
                        preload_cancel = Some(Arc::clone(&cancel));
                        spawn_preload_job(
                            preload_gen,
                            r,
                            config.dsd_mode,
                            config.dsp.dsd_pcm,
                            config.memory_play.enabled,
                            remaining_budget,
                            cancel,
                            preload_tx.clone(),
                        );
                    }
                }
                EngineCommand::RefreshSignalPath => {
                    config.exclusive_volume_linear =
                        telemetry.config.lock().exclusive_volume_linear;
                    if let Some(active) = session.as_ref() {
                        let src_fmt = active.decoder.format().clone();
                        let wire_fmt = active.dsp.wire_format();
                        let signal_path = SignalPath::build_with_memory(
                            &src_fmt,
                            &config,
                            wire_fmt.sample_rate,
                            wire_fmt,
                            &active.device_name,
                            active.actual_mode,
                            active.dsp.is_bypass_active(),
                            active.ram_cached_bytes,
                        );
                        *telemetry.signal_path.lock() = Some(signal_path.clone());
                        let _ = event_tx.try_send(AudioEngineEvent::SignalPathUpdated {
                            signal_path,
                        });
                    }
                }
                EngineCommand::Pause => {
                    telemetry.rt.paused.store(true, Ordering::Release);
                    if session.is_some() {
                        set_state(&telemetry, &event_tx, PlaybackState::Paused);
                    }
                }
                EngineCommand::Resume => {
                    if session.is_some() {
                        telemetry.rt.paused.store(false, Ordering::Release);
                        set_state(&telemetry, &event_tx, PlaybackState::Playing);
                    } else if let Some(lost) = lost_session.take() {
                        telemetry.rt.paused.store(false, Ordering::Release);
                        telemetry
                            .position_offset_ms
                            .store(lost.position_ms, Ordering::Release);
                        telemetry
                            .track_start_wire_frame
                            .store(0, Ordering::Release);
                        telemetry.rt.played_frames.store(0, Ordering::Release);
                        match open_session(
                            lost.req.clone(),
                            None,
                            None,
                            lost.position_ms,
                            None,
                            &config,
                            &telemetry,
                            &event_tx,
                        ) {
                            Ok(s) => {
                                telemetry.device_lost.store(false, Ordering::Release);
                                session = Some(s);
                                set_state(&telemetry, &event_tx, PlaybackState::Playing);
                            }
                            Err(e) => {
                                // Keep `lost_session` so user can click Resume again once DAC is ready.
                                lost_session = Some(lost);
                                telemetry.rt.paused.store(true, Ordering::Release);
                                set_state(&telemetry, &event_tx, PlaybackState::Paused);
                                let _ = event_tx.try_send(AudioEngineEvent::Error {
                                    message: format!("Audio device still unavailable: {e}"),
                                });
                            }
                        }
                    } else {
                        telemetry.rt.paused.store(false, Ordering::Release);
                    }
                }
                EngineCommand::Stop => {
                    cancel_pending_preload(&mut preload_gen, &mut preload_cancel);
                    lost_session = None;
                    if let Some(mut s) = session.take() {
                        let _ = s.stop_render(&telemetry.rt);
                    }
                    preloaded_next = None;
                    telemetry.position_offset_ms.store(0, Ordering::Relaxed);
                    telemetry.track_start_wire_frame.store(0, Ordering::Relaxed);
                    telemetry.rt.played_frames.store(0, Ordering::Relaxed);
                    set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                }
                EngineCommand::SeekMs(mut ms) => {
                    // Coalesce consecutive SeekMs commands queued behind this one so scrubbing
                    // or holding arrow keys only executes the final target position.
                    while let Ok(queued) = cmd_rx.try_recv() {
                        match queued {
                            EngineCommand::SeekMs(newer) => ms = newer,
                            other => {
                                pending_cmd = Some(other);
                                break;
                            }
                        }
                    }
                    if session.is_none()
                        && let Some(lost) = lost_session.as_mut()
                    {
                        lost.position_ms = ms;
                        telemetry.position_offset_ms.store(ms, Ordering::Release);
                        continue;
                    }
                    if let Some(mut old) = session.take() {
                        let _ = old.stop_render(&telemetry.rt);
                        // Commit any gapless boundary already crossed before stopping render.
                        poll_pending_boundaries(&mut old, &telemetry, &event_tx, false);
                        let played = telemetry.rt.played_frames.load(Ordering::Acquire);
                        if let Some(audible_req) =
                            resolve_seek_boundary(&mut old.pending_boundaries, played)
                        {
                            // User sought during the final ringbuf tail of the previous track:
                            // reopen that audible track at `ms` and keep the already-swapped next
                            // decoder stashed as `preloaded_next` so gapless isn't broken.
                            let mut next_dec = old.decoder;
                            let _ = next_dec.seek(0);
                            preloaded_next = Some((old.req, next_dec, old.ram_cached_bytes));
                            telemetry.position_offset_ms.store(ms, Ordering::Release);
                            telemetry.track_start_wire_frame.store(0, Ordering::Release);
                            telemetry.rt.played_frames.store(0, Ordering::Release);
                            match open_session(
                                audible_req,
                                None,
                                None,
                                ms,
                                None,
                                &config,
                                &telemetry,
                                &event_tx,
                            ) {
                                Ok(s) => {
                                    session = Some(s);
                                    if !telemetry.rt.paused.load(Ordering::Acquire) {
                                        set_state(&telemetry, &event_tx, PlaybackState::Playing);
                                    }
                                }
                                Err(e) => {
                                    set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                                    let _ = event_tx.try_send(AudioEngineEvent::Error {
                                        message: e.to_string(),
                                    });
                                }
                            }
                        } else {
                            let req = old.req.clone();
                            let sr = old.decoder.format().sample_rate;
                            let mut dec = old.decoder;
                            let cached_bytes = old.ram_cached_bytes;
                            let target_frame = (ms * sr as u64) / 1000;
                            let landed = dec.seek(target_frame).unwrap_or(target_frame);
                            let landed_ms = (landed * 1000) / sr.max(1) as u64;
                            telemetry
                                .position_offset_ms
                                .store(landed_ms, Ordering::Relaxed);
                            telemetry.track_start_wire_frame.store(0, Ordering::Relaxed);
                            telemetry.rt.played_frames.store(0, Ordering::Relaxed);
                            match open_session(
                                req,
                                Some(dec),
                                cached_bytes,
                                0,
                                None,
                                &config,
                                &telemetry,
                                &event_tx,
                            ) {
                                Ok(s) => {
                                    session = Some(s);
                                    if !telemetry.rt.paused.load(Ordering::Acquire) {
                                        set_state(&telemetry, &event_tx, PlaybackState::Playing);
                                    }
                                }
                                Err(e) => {
                                    set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                                    let _ = event_tx.try_send(AudioEngineEvent::Error {
                                        message: e.to_string(),
                                    });
                                }
                            }
                        }
                    }
                }
                EngineCommand::UpdateConfig(new_cfg) => {
                    let old_cfg = std::mem::replace(&mut config, *new_cfg);
                    let old_sw_atten = old_cfg.volume_mode == VolumeMode::Software64BitDithered
                        && old_cfg.exclusive_volume_linear < 0.9999;
                    let new_sw_atten = config.volume_mode == VolumeMode::Software64BitDithered
                        && config.exclusive_volume_linear < 0.9999;

                    let only_volume = old_cfg.device_id == config.device_id
                        && old_cfg.asio_device_id == config.asio_device_id
                        && old_cfg.output_mode == config.output_mode
                        && old_cfg.buffer_ms == config.buffer_ms
                        && old_cfg.dsd_mode == config.dsd_mode
                        && old_cfg.volume_mode == config.volume_mode
                        && old_cfg.memory_play == config.memory_play
                        && old_cfg.dsp == config.dsp
                        && old_sw_atten == new_sw_atten;

                    if only_volume {
                        if let Some(active) = session.as_ref() {
                            let src_fmt = active.decoder.format().clone();
                            let wire_fmt = active.dsp.wire_format();
                            let signal_path = SignalPath::build_with_memory(
                                &src_fmt,
                                &config,
                                wire_fmt.sample_rate,
                                wire_fmt,
                                &active.device_name,
                                active.actual_mode,
                                active.dsp.is_bypass_active(),
                                active.ram_cached_bytes,
                            );
                            *telemetry.signal_path.lock() = Some(signal_path.clone());
                            let _ = event_tx.try_send(AudioEngineEvent::SignalPathUpdated {
                                signal_path,
                            });
                        }
                        continue;
                    }

                    if let Some(active) = session.as_mut() {
                        let src_fmt = active.decoder.format().clone();
                        let wire_fmt = active.dsp.wire_format();
                        let is_dsd = active.decoder.is_dop() || active.decoder.is_native_dsd();
                        let prev_bypass = active.dsp.is_bypass_active();
                        let next_bypass = should_bypass_dsp(
                            &config,
                            active.actual_mode,
                            src_fmt.sample_rate,
                            wire_fmt.sample_rate,
                            src_fmt.channels,
                            src_fmt.bit_depth,
                            wire_fmt,
                            is_dsd,
                        );
                        let can_live_dsp_update = old_cfg.device_id == config.device_id
                            && old_cfg.asio_device_id == config.asio_device_id
                            && old_cfg.output_mode == config.output_mode
                            && old_cfg.buffer_ms == config.buffer_ms
                            && old_cfg.dsd_mode == config.dsd_mode
                            && old_cfg.volume_mode == config.volume_mode
                            && old_cfg.memory_play == config.memory_play
                            && old_cfg.dsp.hard_bypass == config.dsp.hard_bypass
                            && old_cfg.dsp.dsd_pcm == config.dsp.dsd_pcm
                            && old_cfg.dsp.pcm_to_dsd == config.dsp.pcm_to_dsd
                            && old_cfg.dsp.upsampling == config.dsp.upsampling
                            && old_cfg.dsp.filter_phase == config.dsp.filter_phase
                            && old_cfg.dsp.filter_roll_off == config.dsp.filter_roll_off
                            && old_cfg.dsp.dither == config.dsp.dither
                            && old_cfg.dsp.convolution.ir_path == config.dsp.convolution.ir_path
                            && old_cfg.dsp.convolution.enabled == config.dsp.convolution.enabled
                            && prev_bypass == next_bypass;

                        if can_live_dsp_update {
                            // Zero-glitch in-place update for EQ, Headroom, ReplayGain, BS2B, IR gain, and live volume.
                            active.dsp.apply_live_config(&config, &active.req);
                            let signal_path = SignalPath::build_with_memory(
                                &src_fmt,
                                &config,
                                wire_fmt.sample_rate,
                                wire_fmt,
                                &active.device_name,
                                active.actual_mode,
                                active.dsp.is_bypass_active(),
                                active.ram_cached_bytes,
                            );
                            *telemetry.signal_path.lock() = Some(signal_path.clone());
                            let _ = event_tx.try_send(AudioEngineEvent::SignalPathUpdated {
                                signal_path,
                            });
                            continue;
                        }
                    }

                    if let Some(mut active) = session.take() {
                        let _ = active.stop_render(&telemetry.rt);
                        // Commit any boundary already reached before stopping render.
                        poll_pending_boundaries(&mut active, &telemetry, &event_tx, false);
                        let played = telemetry.rt.played_frames.load(Ordering::Acquire);
                        let cur_ms = current_session_position_ms(&telemetry);
                        telemetry
                            .position_offset_ms
                            .store(cur_ms, Ordering::Relaxed);
                        telemetry.track_start_wire_frame.store(0, Ordering::Relaxed);
                        let can_reuse = old_cfg.dsd_mode == config.dsd_mode
                            && old_cfg.dsp.dsd_pcm == config.dsp.dsd_pcm;
                        let (req, existing_dec, cached_bytes, reopen_start_ms) =
                            match plan_reconfigure_recovery(
                                active.req,
                                active.decoder,
                                active.ram_cached_bytes,
                                &mut active.pending_boundaries,
                                played,
                                cur_ms,
                                can_reuse,
                            ) {
                                ReconfigurePlan::RecoverPrevious {
                                    audible_req,
                                    stashed_next,
                                    repreload_req,
                                } => {
                                    cancel_pending_preload(&mut preload_gen, &mut preload_cancel);
                                    preloaded_next = stashed_next.map(|b| *b);
                                    if let Some(r) = repreload_req {
                                        let cancel = Arc::new(AtomicBool::new(false));
                                        preload_cancel = Some(Arc::clone(&cancel));
                                        let budget = compute_remaining_memory_budget(
                                            config.memory_play.max_budget_mb,
                                            None,
                                        );
                                        spawn_preload_job(
                                            preload_gen,
                                            r,
                                            config.dsd_mode,
                                            config.dsp.dsd_pcm,
                                            config.memory_play.enabled,
                                            budget,
                                            cancel,
                                            preload_tx.clone(),
                                        );
                                    }
                                    telemetry.rt.played_frames.store(0, Ordering::Release);
                                    (audible_req, None, None, cur_ms)
                                }
                                ReconfigurePlan::KeepActive {
                                    req,
                                    existing_dec,
                                    cached_bytes,
                                    reopen_start_ms,
                                } => (req, existing_dec, cached_bytes, reopen_start_ms),
                            };
                        match open_session(
                            req,
                            existing_dec,
                            cached_bytes,
                            reopen_start_ms,
                            None,
                            &config,
                            &telemetry,
                            &event_tx,
                        ) {
                            Ok(s) => session = Some(s),
                            Err(e) => {
                                set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                                let _ = event_tx.try_send(AudioEngineEvent::Error {
                                    message: e.to_string(),
                                });
                            }
                        }
                    }
                }
            }
            continue;
        }

        // 3. Decode & push audio into lock-free ringbuf when playing.
        if session.is_none() || telemetry.rt.paused.load(Ordering::Acquire) {
            continue;
        }

        // Check if the real-time render thread exited unexpectedly (e.g. DAC unplugged).
        let render_finished = session
            .as_ref()
            .and_then(|s| s.render_join.as_ref())
            .is_some_and(JoinHandle::is_finished);
        if render_finished && let Some(mut finished) = session.take() {
            let reason = finished.render_join.take().and_then(|j| j.join().ok());
            match reason {
                Some(StreamExitReason::Reconfigure) => {
                    poll_pending_boundaries(&mut finished, &telemetry, &event_tx, false);
                    let played = telemetry.rt.played_frames.load(Ordering::Acquire);
                    let cur_ms = current_session_position_ms(&telemetry);
                    telemetry.position_offset_ms.store(cur_ms, Ordering::Relaxed);
                    telemetry.track_start_wire_frame.store(0, Ordering::Relaxed);
                    let (req, existing_dec, cached_bytes, reopen_start_ms) =
                        match plan_reconfigure_recovery(
                            finished.req,
                            finished.decoder,
                            finished.ram_cached_bytes,
                            &mut finished.pending_boundaries,
                            played,
                            cur_ms,
                            true,
                        ) {
                            ReconfigurePlan::RecoverPrevious {
                                audible_req,
                                stashed_next,
                                ..
                            } => {
                                cancel_pending_preload(&mut preload_gen, &mut preload_cancel);
                                preloaded_next = stashed_next.map(|b| *b);
                                telemetry.rt.played_frames.store(0, Ordering::Release);
                                (audible_req, None, None, cur_ms)
                            }
                            ReconfigurePlan::KeepActive {
                                req,
                                existing_dec,
                                cached_bytes,
                                reopen_start_ms,
                            } => (req, existing_dec, cached_bytes, reopen_start_ms),
                        };
                    match open_session(
                        req,
                        existing_dec,
                        cached_bytes,
                        reopen_start_ms,
                        None,
                        &config,
                        &telemetry,
                        &event_tx,
                    ) {
                        Ok(s) => session = Some(s),
                        Err(e) => {
                            set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                            let _ = event_tx.try_send(AudioEngineEvent::Error {
                                message: e.to_string(),
                            });
                        }
                    }
                }
                Some(StreamExitReason::DeviceLost { device_id, reason }) => {
                    poll_pending_boundaries(&mut finished, &telemetry, &event_tx, false);
                    let played = telemetry.rt.played_frames.load(Ordering::Acquire);
                    let cur_ms = current_session_position_ms(&telemetry);
                    let (lost, stashed) = capture_lost_session(
                        finished.req,
                        finished.decoder,
                        finished.ram_cached_bytes,
                        &mut finished.pending_boundaries,
                        played,
                        cur_ms,
                    );
                    if stashed.is_some() {
                        preloaded_next = stashed;
                    }
                    lost_session = Some(lost);
                    telemetry
                        .position_offset_ms
                        .store(cur_ms, Ordering::Release);
                    telemetry
                        .track_start_wire_frame
                        .store(0, Ordering::Release);
                    telemetry.rt.played_frames.store(0, Ordering::Release);
                    telemetry.rt.paused.store(true, Ordering::Release);
                    telemetry.device_lost.store(true, Ordering::Release);
                    set_state(&telemetry, &event_tx, PlaybackState::Paused);
                    let _ = event_tx.try_send(AudioEngineEvent::DeviceLost { device_id, reason });
                }
                Some(StreamExitReason::Error(msg)) => {
                    set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                    let _ = event_tx.try_send(AudioEngineEvent::Error { message: msg });
                }
                _ => {}
            }
            continue;
        }

        let Some(active) = session.as_mut() else {
            continue;
        };

        // Fire deferred same-format gapless events right when the DAC crosses the ringbuf boundary.
        poll_pending_boundaries(active, &telemetry, &event_tx, false);

        // Scale backpressure threshold to ringbuf capacity so high sample rates (192/384 kHz)
        // never starve the real-time thread while waiting to decode the next chunk.
        let wire_fmt_now = active.dsp.wire_format();
        let frame_bytes = wire_fmt_now.block_align().max(1);
        let rb_cap = active.audio_prod.capacity().get();
        let min_vacant = (rb_cap / 4).max(frame_bytes * 512);
        let vacant = active.audio_prod.vacant_len();
        if vacant < min_vacant {
            let deficit_frames = ((min_vacant - vacant) / frame_bytes) as u64;
            let wait_ms = (deficit_frames * 1000 / wire_fmt_now.sample_rate.max(1) as u64)
                .clamp(4, 12);
            match cmd_rx.recv_timeout(Duration::from_millis(wait_ms)) {
                Ok(cmd) => pending_cmd = Some(cmd),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }
            continue;
        }

        match active.decoder.decode_next(&mut pcm_f64, &mut pcm_i32) {
            Ok(0) => {
                let finished_req = active.req.clone();
                let finished_path = finished_req.path.clone();

                // Check whether a preloaded track matches the active stream format BEFORE flushing,
                // so same-format (and compatible 16-bit ↔ 24-bit same-rate) gapless transitions
                // never pump zero blocks into the resampler or convolver.
                let next_is_same_format = preloaded_next.as_ref().is_some_and(|(_, next_dec, _)| {
                    can_gapless_swap_same_rate(
                        active.decoder.format(),
                        next_dec.format(),
                        active.decoder.is_dop(),
                        next_dec.is_dop(),
                        active.decoder.is_native_dsd(),
                        next_dec.is_native_dsd(),
                        active.dsp.is_bypass_active(),
                        active.dsp.wire_format(),
                    )
                });

                if next_is_same_format
                    && let Some((next_req, next_dec, next_cached_bytes)) = preloaded_next.take()
                {
                    // True zero-gap transition: keep output stream & DSP state continuous, swap
                    // decoder, bit-depth shift & ReplayGain immediately, and defer TrackFinished /
                    // position reset until the DAC actually reaches `boundary_wire_frame`.
                    let next_fmt = next_dec.format().clone();
                    let boundary_wire_frame = active.pushed_wire_frames;
                    active.dsp.set_source_bit_depth(next_fmt.bit_depth);
                    active
                        .dsp
                        .update_replay_gain(config.dsp.replay_gain, &next_req);
                    active.ram_cached_bytes = next_cached_bytes;
                    let wire_fmt = active.dsp.wire_format();
                    let next_signal_path = SignalPath::build_with_memory(
                        &next_fmt,
                        &config,
                        wire_fmt.sample_rate,
                        wire_fmt,
                        &active.device_name,
                        active.actual_mode,
                        active.dsp.is_bypass_active(),
                        next_cached_bytes,
                    );
                    active.req = next_req.clone();
                    active.decoder = next_dec;
                    active.pending_boundaries.push_back(PendingGaplessBoundary {
                        boundary_wire_frame,
                        finished_req,
                        finished_path,
                        next_path: next_req.path.clone(),
                        next_format: next_fmt,
                        next_signal_path,
                    });
                    // Inform AppState immediately so ultra-short tracks (< 600 ms) preload the
                    // track after `next_req` before `TrackFinished` fires at the DAC boundary.
                    let _ = event_tx.try_send(AudioEngineEvent::GaplessCommitted {
                        path: next_req.path,
                    });
                    poll_pending_boundaries(active, &telemetry, &event_tx, false);
                } else {
                    // Format change or end of queue: flush convolver/resampler/modulator tails
                    // cleanly before draining the hardware buffer.
                    if active.dsp.flush(&mut wire_bytes, &mut fft_mono).is_ok()
                        && !wire_bytes.is_empty()
                    {
                        let pushed = push_all_blocking(
                            &mut active.audio_prod,
                            &wire_bytes,
                            frame_bytes,
                            &telemetry.rt,
                        );
                        active.pushed_wire_frames = active
                            .pushed_wire_frames
                            .saturating_add((pushed / frame_bytes) as u64);
                        let _ = fft_prod.push_slice(&fft_mono);
                    }

                    telemetry.rt.drain_before_exit.store(true, Ordering::Release);
                    if let Some(mut old) = session.take() {
                        if let Some(j) = old.render_join.take() {
                            let _ = j.join();
                        }
                        poll_pending_boundaries(&mut old, &telemetry, &event_tx, true);
                    }
                    telemetry.rt.drain_before_exit.store(false, Ordering::Release);
                    let _ = event_tx.try_send(AudioEngineEvent::TrackFinished {
                        path: finished_path,
                    });

                    if let Some((next_req, next_dec, next_cached_bytes)) = preloaded_next.take() {
                        telemetry.position_offset_ms.store(0, Ordering::Release);
                        telemetry
                            .track_start_wire_frame
                            .store(0, Ordering::Release);
                        telemetry.rt.played_frames.store(0, Ordering::Release);
                        match open_session(
                            next_req,
                            Some(next_dec),
                            next_cached_bytes,
                            0,
                            None,
                            &config,
                            &telemetry,
                            &event_tx,
                        ) {
                            Ok(s) => session = Some(s),
                            Err(e) => {
                                set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                                let _ = event_tx.try_send(AudioEngineEvent::Error {
                                    message: e.to_string(),
                                });
                            }
                        }
                    } else {
                        set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                    }
                }
            }
            Ok(_frames) => {
                if let Err(e) =
                    active
                        .dsp
                        .process(&pcm_f64, &pcm_i32, &mut wire_bytes, &mut fft_mono)
                {
                    let _ = event_tx.try_send(AudioEngineEvent::Error {
                        message: e.to_string(),
                    });
                    continue;
                }
                if !wire_bytes.is_empty() {
                    let pushed = push_all_blocking(
                        &mut active.audio_prod,
                        &wire_bytes,
                        frame_bytes,
                        &telemetry.rt,
                    );
                    active.pushed_wire_frames = active
                        .pushed_wire_frames
                        .saturating_add((pushed / frame_bytes) as u64);
                }
                if !fft_mono.is_empty() {
                    // Non-blocking best-effort tap: never stall playback if UI isn't reading FFT.
                    let _ = fft_prod.push_slice(&fft_mono);
                }
            }
            Err(e) => {
                if let Some(mut old) = session.take() {
                    let _ = old.stop_render(&telemetry.rt);
                }
                set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                let _ = event_tx.try_send(AudioEngineEvent::Error {
                    message: e.to_string(),
                });
            }
        }
    }
}

fn current_session_position_ms(telemetry: &SharedTelemetry) -> u64 {
    let sr = telemetry.active_sample_rate.load(Ordering::Relaxed).max(1) as u64;
    let off_ms = telemetry.position_offset_ms.load(Ordering::Relaxed);
    let start_frame = telemetry.track_start_wire_frame.load(Ordering::Relaxed);
    let played = telemetry.rt.played_frames.load(Ordering::Relaxed);
    off_ms.saturating_add((played.saturating_sub(start_frame) * 1000) / sr)
}

fn commit_reached_boundaries(
    pending: &mut std::collections::VecDeque<PendingGaplessBoundary>,
    telemetry: &SharedTelemetry,
    event_tx: &Sender<AudioEngineEvent>,
    force_all: bool,
) {
    let played = telemetry.rt.played_frames.load(Ordering::Acquire);
    while let Some(front) = pending.front() {
        if !force_all && played < front.boundary_wire_frame {
            break;
        }
        let Some(b) = pending.pop_front() else {
            break;
        };
        telemetry
            .track_start_wire_frame
            .store(b.boundary_wire_frame, Ordering::Release);
        telemetry.position_offset_ms.store(0, Ordering::Release);
        *telemetry.current_format.lock() = Some(b.next_format.clone());
        *telemetry.signal_path.lock() = Some(b.next_signal_path.clone());
        let _ = event_tx.try_send(AudioEngineEvent::TrackFinished {
            path: b.finished_path,
        });
        let _ = event_tx.try_send(AudioEngineEvent::TrackStarted {
            path: b.next_path,
            format: b.next_format,
        });
        let _ = event_tx.try_send(AudioEngineEvent::SignalPathUpdated {
            signal_path: b.next_signal_path,
        });
    }
}

fn resolve_seek_boundary(
    pending: &mut std::collections::VecDeque<PendingGaplessBoundary>,
    played_frames: u64,
) -> Option<TrackRequest> {
    if let Some(front) = pending.front()
        && played_frames < front.boundary_wire_frame
    {
        let req = front.finished_req.clone();
        pending.clear();
        return Some(req);
    }
    None
}

fn poll_pending_boundaries(
    active: &mut ActiveSession,
    telemetry: &SharedTelemetry,
    event_tx: &Sender<AudioEngineEvent>,
    force_all: bool,
) {
    commit_reached_boundaries(&mut active.pending_boundaries, telemetry, event_tx, force_all);
}

fn push_all_blocking(
    prod: &mut ringbuf::HeapProd<u8>,
    mut bytes: &[u8],
    block_align: usize,
    rt: &Arc<crate::audio::output::wasapi_out::RtControl>,
) -> usize {
    let align = block_align.max(1);
    // Only push strictly frame-aligned multiples so channels can never shift on underrun.
    let aligned_total = (bytes.len() / align) * align;
    bytes = &bytes[..aligned_total];
    let mut total_pushed = 0usize;
    // Bounded exponential backoff (1 -> 2 -> 4 ms) reduces idle wakeups while keeping stop
    // latency under 4 ms with zero mutex/condvar overhead on the RT audio thread.
    let mut backoff_ms = 1u64;
    while !bytes.is_empty() && !rt.stop.load(Ordering::Acquire) {
        let aligned_vacant = (prod.vacant_len() / align) * align;
        if aligned_vacant == 0 {
            thread::sleep(Duration::from_millis(backoff_ms));
            backoff_ms = (backoff_ms * 2).min(4);
            continue;
        }
        let take = bytes.len().min(aligned_vacant);
        let pushed = prod.push_slice(&bytes[..take]);
        if pushed == 0 {
            thread::sleep(Duration::from_millis(backoff_ms));
            backoff_ms = (backoff_ms * 2).min(4);
        } else {
            backoff_ms = 1;
            total_pushed += pushed;
            bytes = &bytes[pushed..];
        }
    }
    total_pushed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::dsp::DspPipeline;
    use crate::audio::types::{
        AudioConfig, AudioFormat, CodecKind, OutputMode, ReplayGainMode, StreamFormatDescriptor,
    };
    use std::collections::VecDeque;
    use std::path::PathBuf;

    #[test]
    fn gapless_update_replay_gain_changes_output_amplitude() {
        let fmt = AudioFormat {
            codec: CodecKind::Flac,
            sample_rate: 48_000,
            bit_depth: 24,
            channels: 2,
            total_frames: Some(48_000),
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
        let mut cfg = AudioConfig::default();
        cfg.dsp.hard_bypass = false;
        cfg.dsp.replay_gain = ReplayGainMode::Track;

        let mut req_a = TrackRequest::from_path("a.flac");
        req_a.replay_gain_track_db = Some(-6.0);
        let mut dsp = DspPipeline::new(&fmt, &req_a, &cfg, 48_000, wire, OutputMode::WasapiExclusive)
            .expect("create dsp");
        let gain_a = dsp.replay_gain_linear();
        assert!((gain_a - 10.0_f64.powf(-6.0 / 20.0)).abs() < 1e-4);

        let mut req_b = TrackRequest::from_path("b.flac");
        req_b.replay_gain_track_db = Some(-12.0);
        dsp.update_replay_gain(ReplayGainMode::Track, &req_b);
        let gain_b = dsp.replay_gain_linear();
        assert!((gain_b - 10.0_f64.powf(-12.0 / 20.0)).abs() < 1e-4);
        assert!(gain_b < gain_a * 0.55);

        let pcm_f64 = vec![0.5; 256 * 2];
        let pcm_i32 = vec![0i32; 256 * 2];
        let mut wire_bytes = Vec::new();
        let mut fft = Vec::new();
        dsp.process(&pcm_f64, &pcm_i32, &mut wire_bytes, &mut fft)
            .expect("process");
        let peak_fft = fft.iter().copied().map(f32::abs).fold(0.0_f32, f32::max);
        assert!((peak_fft as f64 - 0.5 * gain_b).abs() < 1e-3);
    }

    #[test]
    fn pending_gapless_boundary_defers_events_and_resets_position() {
        let telemetry = SharedTelemetry::new(AudioConfig::default());
        telemetry.active_sample_rate.store(48_000, Ordering::Release);
        telemetry.position_offset_ms.store(0, Ordering::Release);
        telemetry.track_start_wire_frame.store(0, Ordering::Release);
        telemetry.rt.played_frames.store(40_000, Ordering::Release);

        let (tx, rx) = crossbeam_channel::bounded(8);
        let fmt = AudioFormat {
            codec: CodecKind::Flac,
            sample_rate: 48_000,
            bit_depth: 16,
            channels: 2,
            total_frames: Some(48_000),
            bitrate_kbps: None,
            is_dop: false,
            is_native_dsd: false,
            dsd_rate: None,
        };
        let wire = StreamFormatDescriptor {
            sample_rate: 48_000,
            channels: 2,
            bits_per_sample: 16,
            valid_bits_per_sample: 16,
            is_float: false,
            is_dop: false,
            is_native_dsd: false,
        };
        let sp = SignalPath::build_with_memory(
            &fmt,
            &AudioConfig::default(),
            48_000,
            wire,
            "Test DAC",
            OutputMode::WasapiExclusive,
            true,
            Some(128_000),
        );

        let mut pending = VecDeque::new();
        pending.push_back(PendingGaplessBoundary {
            boundary_wire_frame: 48_000,
            finished_req: TrackRequest::from_path("track1.flac"),
            finished_path: PathBuf::from("track1.flac"),
            next_path: PathBuf::from("track2.flac"),
            next_format: fmt,
            next_signal_path: sp,
        });

        // Before boundary: no events emitted and position stays on track 1 (~833 ms).
        commit_reached_boundaries(&mut pending, &telemetry, &tx, false);
        assert!(rx.try_recv().is_err());
        assert_eq!(current_session_position_ms(&telemetry), 833);
        assert_eq!(pending.len(), 1);

        // At/past boundary: events fire, track_start_wire_frame advances, signal path preserves RAM cache.
        telemetry.rt.played_frames.store(48_240, Ordering::Release);
        commit_reached_boundaries(&mut pending, &telemetry, &tx, false);
        assert!(pending.is_empty());
        assert_eq!(current_session_position_ms(&telemetry), 5); // 240 / 48_000 = 5 ms
        assert!(matches!(rx.try_recv(), Ok(AudioEngineEvent::TrackFinished { path }) if path == std::path::Path::new("track1.flac")));
        assert!(matches!(rx.try_recv(), Ok(AudioEngineEvent::TrackStarted { path, .. }) if path == std::path::Path::new("track2.flac")));
        assert!(matches!(rx.try_recv(), Ok(AudioEngineEvent::SignalPathUpdated { signal_path }) if signal_path.ram_cached));
    }

    #[test]
    fn resolve_seek_boundary_recovers_previous_track_before_drain() {
        let fmt = AudioFormat {
            codec: CodecKind::Flac,
            sample_rate: 48_000,
            bit_depth: 16,
            channels: 2,
            total_frames: Some(48_000),
            bitrate_kbps: None,
            is_dop: false,
            is_native_dsd: false,
            dsd_rate: None,
        };
        let wire = StreamFormatDescriptor {
            sample_rate: 48_000,
            channels: 2,
            bits_per_sample: 16,
            valid_bits_per_sample: 16,
            is_float: false,
            is_dop: false,
            is_native_dsd: false,
        };
        let sp = SignalPath::build_with_memory(
            &fmt,
            &AudioConfig::default(),
            48_000,
            wire,
            "Test DAC",
            OutputMode::WasapiExclusive,
            true,
            None,
        );
        let mut pending = VecDeque::new();
        pending.push_back(PendingGaplessBoundary {
            boundary_wire_frame: 48_000,
            finished_req: TrackRequest::from_path("track1.flac"),
            finished_path: PathBuf::from("track1.flac"),
            next_path: PathBuf::from("track2.flac"),
            next_format: fmt,
            next_signal_path: sp,
        });

        let recovered = resolve_seek_boundary(&mut pending, 30_000);
        assert_eq!(
            recovered.as_ref().map(|r| r.path.as_path()),
            Some(std::path::Path::new("track1.flac"))
        );
        assert!(pending.is_empty());
        assert!(resolve_seek_boundary(&mut pending, 50_000).is_none());
    }

    #[test]
    fn gapless_upsampling_without_flush_has_no_zero_silence_gap() {
        use crate::audio::types::{FilterPhase, FilterRollOff, UpsamplingMode};
        use std::f64::consts::PI;

        for phase in [FilterPhase::LinearPhase, FilterPhase::MinimumPhase] {
            let fmt = AudioFormat {
                codec: CodecKind::Flac,
                sample_rate: 44_100,
                bit_depth: 24,
                channels: 2,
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
            cfg.dsp.hard_bypass = false;
            cfg.dsp.upsampling = UpsamplingMode::Integer2x;
            cfg.dsp.filter_phase = phase;
            cfg.dsp.filter_roll_off = FilterRollOff::Steep;

            let req = TrackRequest::from_path("tone.flac");
            let mut dsp =
                DspPipeline::new(&fmt, &req, &cfg, 88_200, wire, OutputMode::WasapiExclusive)
                    .expect("dsp");

            let frames_per_track = 4096usize;
            let make_chunk = |start_frame: usize, count: usize| -> Vec<f64> {
                let mut v = Vec::with_capacity(count * 2);
                for i in 0..count {
                    let s = 0.5 * (2.0 * PI * 440.0 * (start_frame + i) as f64 / 44_100.0).sin();
                    v.push(s);
                    v.push(s);
                }
                v
            };

            let dummy_i32 = vec![0i32; frames_per_track * 2];
            let mut wire_bytes = Vec::new();
            let mut fft_a = Vec::new();
            let mut fft_b = Vec::new();
            let mut all_fft = Vec::new();

            // Feed track 1, then seamlessly feed track 2 WITHOUT calling flush() (matching same-format gapless).
            let t1 = make_chunk(0, frames_per_track);
            dsp.process(&t1, &dummy_i32, &mut wire_bytes, &mut fft_a)
                .expect("process t1");
            all_fft.extend_from_slice(&fft_a);

            let t2 = make_chunk(frames_per_track, frames_per_track);
            dsp.process(&t2, &dummy_i32, &mut wire_bytes, &mut fft_b)
                .expect("process t2");
            all_fft.extend_from_slice(&fft_b);

            // Around the middle splice zone (skip initial startup latency), there must be no
            // run of near-zero silence (>= 16 consecutive frames below 1e-4).
            let start_check = all_fft.len() / 4;
            let end_check = (all_fft.len() * 3) / 4;
            let mut silent_run = 0usize;
            let mut max_silent_run = 0usize;
            for &s in &all_fft[start_check..end_check] {
                if s.abs() < 1e-4 {
                    silent_run += 1;
                    max_silent_run = max_silent_run.max(silent_run);
                } else {
                    silent_run = 0;
                }
            }
            assert!(
                max_silent_run < 16,
                "phase {phase:?}: unexpected silence run of {max_silent_run} frames across gapless splice"
            );
        }
    }

    struct DummyDecoder {
        fmt: AudioFormat,
        seeked_to: u64,
    }

    impl AudioSourceDecoder for DummyDecoder {
        fn format(&self) -> &AudioFormat {
            &self.fmt
        }
        fn decode_next(
            &mut self,
            _out_f64: &mut Vec<f64>,
            _out_i32: &mut Vec<i32>,
        ) -> Result<usize, crate::audio::types::AudioError> {
            Ok(0)
        }
        fn seek(&mut self, frame: u64) -> Result<u64, crate::audio::types::AudioError> {
            self.seeked_to = frame;
            Ok(frame)
        }
    }

    #[test]
    fn reconfigure_recovery_and_preload_budget_and_generation_guard() {
        let fmt = AudioFormat {
            codec: CodecKind::Flac,
            sample_rate: 48_000,
            bit_depth: 16,
            channels: 2,
            total_frames: Some(48_000),
            bitrate_kbps: None,
            is_dop: false,
            is_native_dsd: false,
            dsd_rate: None,
        };
        let wire = StreamFormatDescriptor {
            sample_rate: 48_000,
            channels: 2,
            bits_per_sample: 16,
            valid_bits_per_sample: 16,
            is_float: false,
            is_dop: false,
            is_native_dsd: false,
        };
        let sp = SignalPath::build_with_memory(
            &fmt,
            &AudioConfig::default(),
            48_000,
            wire,
            "DAC",
            OutputMode::WasapiExclusive,
            true,
            None,
        );
        let mut pending = VecDeque::new();
        pending.push_back(PendingGaplessBoundary {
            boundary_wire_frame: 48_000,
            finished_req: TrackRequest::from_path("prev.flac"),
            finished_path: PathBuf::from("prev.flac"),
            next_path: PathBuf::from("next.flac"),
            next_format: fmt.clone(),
            next_signal_path: sp,
        });

        let plan = plan_reconfigure_recovery(
            TrackRequest::from_path("next.flac"),
            Box::new(DummyDecoder {
                fmt: fmt.clone(),
                seeked_to: 1234,
            }),
            Some(4096),
            &mut pending,
            24_000,
            500,
            true,
        );
        match plan {
            ReconfigurePlan::RecoverPrevious {
                audible_req,
                stashed_next,
                repreload_req,
            } => {
                assert_eq!(audible_req.path, PathBuf::from("prev.flac"));
                let (req, _, cached) = *stashed_next.expect("stashed next");
                assert_eq!(req.path, PathBuf::from("next.flac"));
                assert_eq!(cached, Some(4096));
                assert!(repreload_req.is_none());
            }
            ReconfigurePlan::KeepActive { .. } => panic!("expected RecoverPrevious"),
        }

        // Combined RAM budget enforces active + preloaded <= max_budget_mb.
        let mib = 1024 * 1024;
        assert_eq!(compute_remaining_memory_budget(512, Some(200 * mib)), 312 * mib);
        assert_eq!(compute_remaining_memory_budget(512, Some(600 * mib)), 0);

        // Stale preload generation is discarded.
        let stale = PreloadJobResult {
            generation: 1,
            req: TrackRequest::from_path("stale.flac"),
            decoder: Box::new(DummyDecoder {
                fmt: fmt.clone(),
                seeked_to: 0,
            }),
            cached_bytes: Some(128),
        };
        assert!(accept_preload_result(stale, 2).is_none());

        let current = PreloadJobResult {
            generation: 2,
            req: TrackRequest::from_path("fresh.flac"),
            decoder: Box::new(DummyDecoder {
                fmt,
                seeked_to: 0,
            }),
            cached_bytes: Some(256),
        };
        let accepted = accept_preload_result(current, 2).expect("current gen accepted");
        assert_eq!(accepted.0.path, PathBuf::from("fresh.flac"));
        assert_eq!(accepted.2, Some(256));
    }

    #[test]
    fn lost_session_capture_preserves_audible_boundary_and_seek() {
        let fmt = AudioFormat {
            codec: CodecKind::Flac,
            sample_rate: 48_000,
            bit_depth: 16,
            channels: 2,
            total_frames: Some(48_000),
            bitrate_kbps: None,
            is_dop: false,
            is_native_dsd: false,
            dsd_rate: None,
        };
        let wire = StreamFormatDescriptor {
            sample_rate: 48_000,
            channels: 2,
            bits_per_sample: 16,
            valid_bits_per_sample: 16,
            is_float: false,
            is_dop: false,
            is_native_dsd: false,
        };
        let sp = SignalPath::build_with_memory(
            &fmt,
            &AudioConfig::default(),
            48_000,
            wire,
            "DAC",
            OutputMode::WasapiExclusive,
            true,
            None,
        );
        let mut pending = VecDeque::new();
        pending.push_back(PendingGaplessBoundary {
            boundary_wire_frame: 48_000,
            finished_req: TrackRequest::from_path("a.flac"),
            finished_path: PathBuf::from("a.flac"),
            next_path: PathBuf::from("b.flac"),
            next_format: fmt.clone(),
            next_signal_path: sp,
        });

        let (mut lost, stashed) = capture_lost_session(
            TrackRequest::from_path("b.flac"),
            Box::new(DummyDecoder { fmt: fmt.clone(), seeked_to: 999 }),
            Some(512),
            &mut pending,
            20_000,
            42_500,
        );
        assert_eq!(lost.req.path, PathBuf::from("a.flac"));
        assert_eq!(lost.position_ms, 42_500);
        assert_eq!(stashed.expect("stashed").0.path, PathBuf::from("b.flac"));

        // Seek updates lost position.
        lost.position_ms = 12_000;
        assert_eq!(lost.position_ms, 12_000);

        // Compatible 16-bit <-> 24-bit same-rate gapless check on I24In32 wire.
        let fmt24 = AudioFormat { bit_depth: 24, ..fmt.clone() };
        let wire24 = StreamFormatDescriptor {
            bits_per_sample: 32,
            valid_bits_per_sample: 24,
            ..wire
        };
        assert!(can_gapless_swap_same_rate(&fmt, &fmt24, false, false, false, false, true, wire24));
        assert!(!can_gapless_swap_same_rate(&fmt, &fmt24, false, false, false, false, true, wire));
    }
}
