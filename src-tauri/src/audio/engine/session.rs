//! Session setup helper negotiating hardware formats (ASIO / WASAPI), optional
//! Memory Play RAM caching, DSP pipeline construction, ringbuf pre-fill, and
//! real-time render thread spawning.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;

use crossbeam_channel::Sender;
use ringbuf::traits::{Observer, Producer, Split};
use ringbuf::HeapRb;

use crate::audio::decoder::{open_decoder_with_config, AudioSourceDecoder};
use crate::audio::dsp::dsd_modulator::SigmaDeltaModulator;
use crate::audio::dsp::resampler::resolve_target_sample_rate;
use crate::audio::dsp::DspPipeline;
use crate::audio::memory_play::{try_preload_track_abortable, MemoryPreloadResult};
use crate::audio::output::asio_out::{list_asio_devices, run_asio_render_loop};
use crate::audio::output::wasapi_out::{
    negotiate_exclusive_dop, negotiate_format, open_device, probe_device_exclusive_rates_cached,
    run_wasapi_render_loop,
};
use crate::audio::output::StreamExitReason;
use crate::audio::signal_path::SignalPath;
use crate::audio::types::{
    AudioConfig, AudioEngineEvent, AudioError, NoticeLevel, OutputMode, PcmToDsdRate,
    StreamFormatDescriptor, TrackRequest, UpsamplingMode,
};

use super::{ActiveSession, SharedTelemetry};

#[allow(clippy::too_many_arguments)]
pub(super) fn open_session(
    req: TrackRequest,
    existing_decoder: Option<Box<dyn AudioSourceDecoder>>,
    mut ram_cached_bytes: Option<usize>,
    start_ms: u64,
    play_generation: Option<u64>,
    config: &AudioConfig,
    telemetry: &Arc<SharedTelemetry>,
    event_tx: &Sender<AudioEngineEvent>,
) -> Result<ActiveSession, AudioError> {
    let is_fresh_decoder = existing_decoder.is_none();
    let mut decoder = match existing_decoder {
        Some(d) => d,
        None => open_decoder_with_config(&req, config.dsd_mode, config.dsp.dsd_pcm)?,
    };

    // Memory Play: pre-decode full track into RAM when enabled and not already cached.
    // Aborts immediately if a newer `Play` command supersedes `play_generation`.
    if config.memory_play.enabled && ram_cached_bytes.is_none() && !decoder.is_memory_cached() {
        let budget_bytes = (config.memory_play.max_budget_mb as usize).saturating_mul(1024 * 1024);
        match try_preload_track_abortable(decoder.as_mut(), budget_bytes, || {
            play_generation
                .is_some_and(|g| telemetry.playback_generation.load(Ordering::Acquire) > g)
        }) {
            Ok(Some(MemoryPreloadResult::Cached {
                decoder: mem_dec,
                bytes_used,
            })) => {
                decoder = mem_dec;
                ram_cached_bytes = Some(bytes_used);
            }
            Ok(Some(MemoryPreloadResult::SkippedOverBudget { estimated_bytes })) => {
                let _ = event_tx.try_send(AudioEngineEvent::Notice {
                    level: NoticeLevel::Info,
                    message: format!(
                        "Track exceeds RAM budget ({:.0} MB > {} MB) — using streaming buffer",
                        estimated_bytes as f64 / (1024.0 * 1024.0),
                        config.memory_play.max_budget_mb
                    ),
                });
            }
            Ok(None) => {
                return Err(AudioError::InvalidState(
                    "play session superseded during Memory Play preload".to_owned(),
                ));
            }
            Err(e) => {
                let _ = event_tx.try_send(AudioEngineEvent::Notice {
                    level: NoticeLevel::Warning,
                    message: format!("Memory Play preload failed ({e}) — using streaming buffer"),
                });
            }
        }
    }

    // Apply initial seek offset before ringbuf pre-fill when resuming a restored session.
    if is_fresh_decoder && start_ms > 0 {
        let sr = decoder.format().sample_rate.max(1);
        let target_frame = (start_ms * sr as u64) / 1000;
        let landed = decoder.seek(target_frame).unwrap_or(target_frame);
        let landed_ms = (landed * 1000) / sr as u64;
        telemetry
            .position_offset_ms
            .store(landed_ms, Ordering::Release);
    }

    let source_fmt = decoder.format().clone();
    let is_dop = decoder.is_dop();
    let is_native_dsd = decoder.is_native_dsd();

    // Branch cleanly between ASIO and WASAPI backends (with safe fallback from ASIO -> WASAPI Shared).
    let (
        device_id,
        device_name,
        actual_mode,
        wire,
        wasapi_negotiated,
    ) = if config.output_mode == OutputMode::Asio {
        let asio_drivers = list_asio_devices();
        let chosen = config
            .asio_device_id
            .as_deref()
            .and_then(|id| asio_drivers.iter().find(|d| d.id == id))
            .or_else(|| asio_drivers.first());

        if let Some(drv) = chosen {
            let (target_rate, rate_notice) = if is_dop || is_native_dsd || config.dsp.upsampling == UpsamplingMode::Off {
                (source_fmt.sample_rate, None)
            } else {
                resolve_target_sample_rate(
                    source_fmt.sample_rate,
                    config.dsp.upsampling,
                    &drv.supported_exclusive_rates,
                )
            };
            if let Some(msg) = rate_notice {
                let _ = event_tx.try_send(AudioEngineEvent::Notice {
                    level: NoticeLevel::Warning,
                    message: msg,
                });
            }
            let wire = if is_native_dsd {
                StreamFormatDescriptor {
                    sample_rate: target_rate,
                    channels: source_fmt.channels,
                    bits_per_sample: 8,
                    valid_bits_per_sample: 8,
                    is_float: false,
                    is_dop: false,
                    is_native_dsd: true,
                }
            } else if !config.dsp.hard_bypass
                && let Some(mod_dsd_rate) =
                    SigmaDeltaModulator::target_dsd_rate_hz(config.dsp.pcm_to_dsd.rate, source_fmt.sample_rate)
            {
                StreamFormatDescriptor {
                    sample_rate: mod_dsd_rate / 8,
                    channels: source_fmt.channels,
                    bits_per_sample: 8,
                    valid_bits_per_sample: 8,
                    is_float: false,
                    is_dop: false,
                    is_native_dsd: true,
                }
            } else if is_dop {
                StreamFormatDescriptor {
                    sample_rate: target_rate,
                    channels: source_fmt.channels,
                    bits_per_sample: 24,
                    valid_bits_per_sample: 24,
                    is_float: false,
                    is_dop: true,
                    is_native_dsd: false,
                }
            } else {
                let bps = if source_fmt.bit_depth <= 16 {
                    16
                } else if source_fmt.bit_depth <= 24 {
                    24
                } else {
                    32
                };
                StreamFormatDescriptor {
                    sample_rate: target_rate,
                    channels: source_fmt.channels,
                    bits_per_sample: bps,
                    valid_bits_per_sample: bps,
                    is_float: false,
                    is_dop: false,
                    is_native_dsd: false,
                }
            };
            (
                drv.id.clone(),
                drv.name.clone(),
                OutputMode::Asio,
                wire,
                None,
            )
        } else {
            let _ = event_tx.try_send(AudioEngineEvent::Notice {
                level: NoticeLevel::Warning,
                message: "No ASIO driver detected — falling back to WASAPI Shared mode".to_owned(),
            });
            let (device, dev_id, dev_name) = open_device(config.device_id.as_deref())?;
            let neg = negotiate_format(
                &device,
                &dev_id,
                &dev_name,
                source_fmt.sample_rate,
                source_fmt.bit_depth,
                source_fmt.channels,
                is_dop,
                OutputMode::WasapiShared,
            )?;
            (neg.device_id.clone(), neg.device_name.clone(), neg.actual_mode, neg.wire, Some(neg))
        }
    } else {
        let (device, dev_id, dev_name) = open_device(config.device_id.as_deref())?;

        // Attempt PCM -> DSD via DoP v1.1 on WASAPI Exclusive when enabled by user.
        let mut dop_negotiated = None;
        if config.output_mode == OutputMode::WasapiExclusive
            && !config.dsp.hard_bypass
            && !is_dop
            && !is_native_dsd
            && config.dsp.pcm_to_dsd.rate != PcmToDsdRate::Off
            && let Some(mod_dsd_rate) = SigmaDeltaModulator::target_dsd_rate_hz(
                config.dsp.pcm_to_dsd.rate,
                source_fmt.sample_rate,
            )
        {
            let dop_rate = mod_dsd_rate / 16;
            match negotiate_exclusive_dop(&device, &dev_id, &dev_name, dop_rate, source_fmt.channels)? {
                Some(neg) => dop_negotiated = Some(neg),
                None => {
                    let _ = event_tx.try_send(AudioEngineEvent::Notice {
                        level: NoticeLevel::Warning,
                        message: format!(
                            "DAC does not support DoP at {:.1} kHz ({:?}) in WASAPI Exclusive — falling back to PCM",
                            dop_rate as f64 / 1000.0,
                            config.dsp.pcm_to_dsd.rate
                        ),
                    });
                }
            }
        }

        let neg = if let Some(neg) = dop_negotiated {
            neg
        } else {
            // Only probe the active DAC's exclusive rates when upsampling is enabled.
            let (target_rate, rate_notice) =
                if is_dop || is_native_dsd || config.dsp.upsampling == UpsamplingMode::Off {
                    (source_fmt.sample_rate, None)
                } else {
                    let device_rates = probe_device_exclusive_rates_cached(&device, &dev_id);
                    resolve_target_sample_rate(
                        source_fmt.sample_rate,
                        config.dsp.upsampling,
                        &device_rates,
                    )
                };
            if let Some(msg) = rate_notice {
                let _ = event_tx.try_send(AudioEngineEvent::Notice {
                    level: NoticeLevel::Warning,
                    message: msg,
                });
            }
            let neg = negotiate_format(
                &device,
                &dev_id,
                &dev_name,
                target_rate,
                source_fmt.bit_depth,
                source_fmt.channels,
                is_dop,
                config.output_mode,
            )?;
            if let Some(msg) = &neg.notice {
                let _ = event_tx.try_send(AudioEngineEvent::Notice {
                    level: NoticeLevel::Warning,
                    message: msg.clone(),
                });
            }
            neg
        };
        (neg.device_id.clone(), neg.device_name.clone(), neg.actual_mode, neg.wire, Some(neg))
    };

    let effective_target_rate = wire.sample_rate;
    let dsp = DspPipeline::with_live_handles(
        &source_fmt,
        &req,
        config,
        effective_target_rate,
        wire,
        actual_mode,
        telemetry.dsp_live.clone(),
    )?;

    let signal_path = SignalPath::build_with_memory(
        &source_fmt,
        config,
        effective_target_rate,
        wire,
        &device_name,
        actual_mode,
        dsp.is_bypass_active(),
        ram_cached_bytes,
    );

    // Allocate generous lock-free SPSC ring buffer (~600 ms minimum) so high sample rates
    // (192/384/768 kHz) stay deeply cushioned against OS scheduler jitter and disk latency.
    let rb_ms = config.buffer_ms.max(600) as usize;
    let block_align = wire.block_align().max(1);
    let rb_bytes = ((wire.sample_rate as usize * rb_ms) / 1000) * block_align;
    let rb = HeapRb::<u8>::new(rb_bytes.max(65_536));
    let (mut audio_prod, mut audio_cons) = rb.split();

    let mut dsp = dsp;

    // Pre-fill ~150 ms of decoded/resampled wire audio BEFORE opening the output stream.
    let prefill_target_bytes = ((wire.sample_rate as usize * 150) / 1000) * block_align;
    let mut prefilled = 0usize;
    let mut pf_f64 = Vec::<f64>::new();
    let mut pf_i32 = Vec::<i32>::new();
    let mut pf_wire = Vec::<u8>::new();
    let mut pf_fft = Vec::<f32>::new();
    while prefilled < prefill_target_bytes && audio_prod.vacant_len() >= block_align {
        match decoder.decode_next(&mut pf_f64, &mut pf_i32) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if dsp.process(&pf_f64, &pf_i32, &mut pf_wire, &mut pf_fft).is_ok()
                    && !pf_wire.is_empty()
                {
                    let aligned_len = (pf_wire.len() / block_align) * block_align;
                    let aligned_vacant = (audio_prod.vacant_len() / block_align) * block_align;
                    let to_push = aligned_len.min(aligned_vacant);
                    if to_push == 0 {
                        break;
                    }
                    let pushed = audio_prod.push_slice(&pf_wire[..to_push]);
                    prefilled += pushed;
                }
            }
        }
    }

    telemetry.rt.stop.store(false, Ordering::Release);
    telemetry.rt.reconfigure.store(false, Ordering::Release);
    telemetry.rt.drain_before_exit.store(false, Ordering::Release);
    telemetry.rt.played_frames.store(0, Ordering::Relaxed);
    telemetry
        .track_start_wire_frame
        .store(0, Ordering::Release);
    telemetry
        .active_sample_rate
        .store(wire.sample_rate, Ordering::Relaxed);
    telemetry
        .fft_sample_rate
        .store(dsp.fft_sample_rate(), Ordering::Relaxed);
    telemetry.device_lost.store(false, Ordering::Release);

    *telemetry.current_format.lock() = Some(source_fmt.clone());
    *telemetry.signal_path.lock() = Some(signal_path.clone());

    let _ = event_tx.try_send(AudioEngineEvent::TrackStarted {
        path: req.path.clone(),
        format: source_fmt,
    });
    let _ = event_tx.try_send(AudioEngineEvent::SignalPathUpdated { signal_path });

    let rt_clone = Arc::clone(&telemetry.rt);
    let buffer_ms = config.buffer_ms;

    let render_join = if actual_mode == OutputMode::Asio {
        let asio_id = device_id.clone();
        thread::Builder::new()
            .name("vesper-asio-rt".to_owned())
            .spawn(move || run_asio_render_loop(&asio_id, wire, &mut audio_cons, &rt_clone))
            .map_err(|e| AudioError::Output(format!("failed to spawn ASIO RT thread: {e}")))?
    } else {
        let negotiated_clone = wasapi_negotiated
            .ok_or_else(|| AudioError::Output("missing WASAPI negotiated format".to_owned()))?;
        let thread_device_id = device_id.clone();
        thread::Builder::new()
            .name("vesper-wasapi-rt".to_owned())
            .spawn(move || {
                let Ok((rt_dev, _, _)) = open_device(Some(&thread_device_id)) else {
                    return StreamExitReason::DeviceLost {
                        device_id: thread_device_id,
                        reason: "DAC unavailable".to_owned(),
                    };
                };
                run_wasapi_render_loop(&rt_dev, &negotiated_clone, buffer_ms, &mut audio_cons, &rt_clone)
            })
            .map_err(|e| AudioError::Output(format!("failed to spawn RT audio thread: {e}")))?
    };

    Ok(ActiveSession {
        req,
        decoder,
        dsp,
        audio_prod,
        render_join: Some(render_join),
        device_id,
        device_name,
        actual_mode,
        ram_cached_bytes,
        pushed_wire_frames: (prefilled / block_align) as u64,
        pending_boundaries: VecDeque::new(),
    })
}
