//! Decoder/DSP orchestrator worker thread handling playback commands, gapless
//! transitions, device hot-plug notifications, and bounded-backoff ringbuf feeding.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, TryRecvError};
use ringbuf::traits::{Observer, Producer};

use crate::audio::decoder::{open_decoder_with_config, AudioSourceDecoder};
use crate::audio::memory_play::{try_preload_track, MemoryPreloadResult};
use crate::audio::output::device_monitor::DeviceNotification;
use crate::audio::output::StreamExitReason;
use crate::audio::types::{AudioEngineEvent, PlaybackState, TrackRequest, VolumeMode};

use super::session::open_session;
use super::{set_state, ActiveSession, EngineCommand, SharedTelemetry};

pub(super) fn run_decoder_orchestrator(
    cmd_rx: Receiver<EngineCommand>,
    dev_rx: Receiver<DeviceNotification>,
    event_tx: Sender<AudioEngineEvent>,
    telemetry: Arc<SharedTelemetry>,
    mut fft_prod: ringbuf::HeapProd<f32>,
) {
    let mut config = telemetry.config.lock().clone();
    let mut session: Option<ActiveSession> = None;
    let mut preloaded_next: Option<(TrackRequest, Box<dyn AudioSourceDecoder>)> = None;
    let mut pcm_f64 = Vec::<f64>::with_capacity(8192);
    let mut pcm_i32 = Vec::<i32>::with_capacity(8192);
    let mut wire_bytes = Vec::<u8>::with_capacity(32_768);
    let mut fft_mono = Vec::<f32>::with_capacity(4096);

    loop {
        // 1. Drain any pending Windows device hot-plug notifications.
        while let Ok(note) = dev_rx.try_recv() {
            let _ = event_tx.try_send(AudioEngineEvent::DevicesChanged);
            if let DeviceNotification::Removed { device_id }
            | DeviceNotification::StateChanged {
                device_id,
                active: false,
            } = note
                && let Some(active) = &session
                && active.device_id == device_id
            {
                if let Some(mut s) = session.take() {
                    let _ = s.stop_render(&telemetry.rt);
                }
                telemetry.device_lost.store(true, Ordering::Release);
                set_state(&telemetry, &event_tx, PlaybackState::Paused);
                let _ = event_tx.try_send(AudioEngineEvent::DeviceLost {
                    device_id,
                    reason: "DAC disconnected â€” playback paused".to_owned(),
                });
            }
        }

        // 2. Process all queued commands (block briefly when idle).
        let next_cmd = if session.is_some()
            && !telemetry.rt.paused.load(Ordering::Acquire)
        {
            match cmd_rx.try_recv() {
                Ok(c) => Some(c),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => break,
            }
        } else {
            match cmd_rx.recv_timeout(Duration::from_millis(25)) {
                Ok(c) => Some(c),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => None,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }
        };

        if let Some(cmd) = next_cmd {
            match cmd {
                EngineCommand::Shutdown => {
                    if let Some(mut s) = session.take() {
                        let _ = s.stop_render(&telemetry.rt);
                    }
                    break;
                }
                EngineCommand::Play { req, generation } => {
                    if let Some(mut s) = session.take() {
                        let _ = s.stop_render(&telemetry.rt);
                    }
                    preloaded_next = None;
                    if generation < telemetry.playback_generation.load(Ordering::Acquire) {
                        continue;
                    }
                    telemetry.rt.paused.store(false, Ordering::Release);
                    telemetry.position_offset_ms.store(0, Ordering::Release);
                    telemetry.rt.played_frames.store(0, Ordering::Release);
                    match open_session(req, None, None, &config, &telemetry, &event_tx) {
                        Ok(s) => {
                            telemetry
                                .active_generation
                                .store(generation, Ordering::Release);
                            session = Some(s);
                            set_state(&telemetry, &event_tx, PlaybackState::Playing);
                        }
                        Err(e) => {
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
                    preloaded_next = maybe_req.and_then(|r| {
                        let mut dec = open_decoder_with_config(&r, config.dsd_mode, config.dsp.dsd_pcm).ok()?;
                        let mut cached_bytes = None;
                        if config.memory_play.enabled {
                            let budget = (config.memory_play.max_budget_mb as usize)
                                .saturating_mul(1024 * 1024);
                            if let Ok(MemoryPreloadResult::Cached { decoder, bytes_used }) =
                                try_preload_track(dec.as_mut(), budget)
                            {
                                dec = decoder;
                                cached_bytes = Some(bytes_used);
                            }
                        }
                        let _ = cached_bytes;
                        Some((r, dec))
                    });
                }
                EngineCommand::Pause => {
                    telemetry.rt.paused.store(true, Ordering::Release);
                    if session.is_some() {
                        set_state(&telemetry, &event_tx, PlaybackState::Paused);
                    }
                }
                EngineCommand::Resume => {
                    telemetry.rt.paused.store(false, Ordering::Release);
                    if session.is_some() {
                        set_state(&telemetry, &event_tx, PlaybackState::Playing);
                    }
                }
                EngineCommand::Stop => {
                    if let Some(mut s) = session.take() {
                        let _ = s.stop_render(&telemetry.rt);
                    }
                    preloaded_next = None;
                    telemetry.position_offset_ms.store(0, Ordering::Relaxed);
                    telemetry.rt.played_frames.store(0, Ordering::Relaxed);
                    set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                }
                EngineCommand::SeekMs(ms) => {
                    if let Some(active) = session.take() {
                        let req = active.req.clone();
                        let sr = active.decoder.format().sample_rate;
                        let mut dec = active.decoder;
                        let mut old = ActiveSession {
                            req: req.clone(),
                            decoder: dec,
                            dsp: active.dsp,
                            audio_prod: active.audio_prod,
                            render_join: active.render_join,
                            device_id: active.device_id,
                            ram_cached_bytes: active.ram_cached_bytes,
                        };
                        let _ = old.stop_render(&telemetry.rt);
                        dec = old.decoder;
                        let cached_bytes = old.ram_cached_bytes;
                        let target_frame = (ms * sr as u64) / 1000;
                        let landed = dec.seek(target_frame).unwrap_or(target_frame);
                        let landed_ms = (landed * 1000) / sr.max(1) as u64;
                        telemetry
                            .position_offset_ms
                            .store(landed_ms, Ordering::Relaxed);
                        telemetry.rt.played_frames.store(0, Ordering::Relaxed);
                        match open_session(req, Some(dec), cached_bytes, &config, &telemetry, &event_tx) {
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

                    if !only_volume
                        && let Some(mut active) = session.take()
                    {
                        let _ = active.stop_render(&telemetry.rt);
                        let req = active.req.clone();
                        let cur_ms = {
                            let sr = telemetry
                                .active_sample_rate
                                .load(Ordering::Relaxed)
                                .max(1) as u64;
                            let off_ms = telemetry.position_offset_ms.load(Ordering::Relaxed);
                            let played = telemetry.rt.played_frames.load(Ordering::Relaxed);
                            off_ms.saturating_add((played * 1000) / sr)
                        };
                        telemetry
                            .position_offset_ms
                            .store(cur_ms, Ordering::Relaxed);
                        let (existing_dec, cached_bytes) = if old_cfg.dsd_mode == config.dsd_mode {
                            let mut dec = active.decoder;
                            let target_frame = (cur_ms * dec.format().sample_rate as u64) / 1000;
                            let _ = dec.seek(target_frame);
                            (Some(dec), active.ram_cached_bytes)
                        } else {
                            (None, None)
                        };
                        match open_session(
                            req,
                            existing_dec,
                            cached_bytes,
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
                    let req = finished.req.clone();
                    let cur_ms = {
                        let sr = telemetry
                            .active_sample_rate
                            .load(Ordering::Relaxed)
                            .max(1) as u64;
                        let off_ms = telemetry.position_offset_ms.load(Ordering::Relaxed);
                        let played = telemetry.rt.played_frames.load(Ordering::Relaxed);
                        off_ms.saturating_add((played * 1000) / sr)
                    };
                    telemetry.position_offset_ms.store(cur_ms, Ordering::Relaxed);
                    let mut dec = finished.decoder;
                    let target_frame = (cur_ms * dec.format().sample_rate as u64) / 1000;
                    let _ = dec.seek(target_frame);
                    match open_session(
                        req,
                        Some(dec),
                        finished.ram_cached_bytes,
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

        // Scale backpressure threshold to ringbuf capacity so high sample rates (192/384 kHz)
        // never starve the real-time thread while waiting to decode the next chunk.
        let frame_bytes = active.dsp.wire_format().block_align().max(1);
        let rb_cap = active.audio_prod.capacity().get();
        let min_vacant = (rb_cap / 4).max(frame_bytes * 512);
        if active.audio_prod.vacant_len() < min_vacant {
            thread::sleep(Duration::from_millis(1));
            continue;
        }

        match active.decoder.decode_next(&mut pcm_f64, &mut pcm_i32) {
            Ok(0) => {
                // Flush resampler tail.
                if active.dsp.flush(&mut wire_bytes, &mut fft_mono).is_ok()
                    && !wire_bytes.is_empty()
                {
                    push_all_blocking(&mut active.audio_prod, &wire_bytes, frame_bytes, &telemetry.rt);
                    let _ = fft_prod.push_slice(&fft_mono);
                }

                let finished_path = active.req.path.clone();
                let _ = event_tx.try_send(AudioEngineEvent::TrackFinished {
                    path: finished_path,
                });

                // Gapless transition to pre-loaded next track if available.
                if let Some((next_req, next_dec)) = preloaded_next.take() {
                    let same_format = next_dec.format().sample_rate
                        == active.decoder.format().sample_rate
                        && next_dec.format().channels == active.decoder.format().channels
                        && next_dec.format().bit_depth == active.decoder.format().bit_depth
                        && next_dec.is_dop() == active.decoder.is_dop()
                        && next_dec.is_native_dsd() == active.decoder.is_native_dsd();

                    if same_format {
                        // True zero-gap transition: keep WASAPI stream open and swap decoder in place!
                        let next_fmt = next_dec.format().clone();
                        active.req = next_req.clone();
                        active.decoder = next_dec;
                        telemetry.position_offset_ms.store(0, Ordering::Relaxed);
                        telemetry.rt.played_frames.store(0, Ordering::Relaxed);
                        *telemetry.current_format.lock() = Some(next_fmt.clone());
                        let _ = event_tx.try_send(AudioEngineEvent::TrackStarted {
                            path: next_req.path,
                            format: next_fmt,
                        });
                    } else {
                        // Different sample rate / bit depth: drain current WASAPI buffer cleanly,
                        // close stream, and re-open at the new native rate without glitching.
                        telemetry.rt.drain_before_exit.store(true, Ordering::Release);
                        if let Some(mut old) = session.take()
                            && let Some(j) = old.render_join.take()
                        {
                            let _ = j.join();
                        }
                        telemetry.rt.drain_before_exit.store(false, Ordering::Release);
                        telemetry.position_offset_ms.store(0, Ordering::Release);
                        telemetry.rt.played_frames.store(0, Ordering::Release);
                        match open_session(next_req, Some(next_dec), None, &config, &telemetry, &event_tx)
                        {
                            Ok(s) => session = Some(s),
                            Err(e) => {
                                set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                                let _ = event_tx.try_send(AudioEngineEvent::Error {
                                    message: e.to_string(),
                                });
                            }
                        }
                    }
                } else {
                    // No next track: drain hardware buffer and stop cleanly.
                    telemetry.rt.drain_before_exit.store(true, Ordering::Release);
                    if let Some(mut old) = session.take()
                        && let Some(j) = old.render_join.take()
                    {
                        let _ = j.join();
                    }
                    telemetry.rt.drain_before_exit.store(false, Ordering::Release);
                    set_state(&telemetry, &event_tx, PlaybackState::Stopped);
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
                    push_all_blocking(&mut active.audio_prod, &wire_bytes, frame_bytes, &telemetry.rt);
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

fn push_all_blocking(
    prod: &mut ringbuf::HeapProd<u8>,
    mut bytes: &[u8],
    block_align: usize,
    rt: &Arc<crate::audio::output::wasapi_out::RtControl>,
) {
    let align = block_align.max(1);
    // Only push strictly frame-aligned multiples so channels can never shift on underrun.
    let aligned_total = (bytes.len() / align) * align;
    bytes = &bytes[..aligned_total];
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
            bytes = &bytes[pushed..];
        }
    }
}
