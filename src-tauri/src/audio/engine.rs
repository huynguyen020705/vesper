//! Multi-threaded lock-free AudioEngine orchestrator with gapless pre-loading
//! and automatic sample-rate / bit-depth switching.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{bounded, unbounded, Receiver, Sender, TryRecvError};
use parking_lot::Mutex;
use ringbuf::traits::{Observer, Producer, Split};
use ringbuf::{HeapCons, HeapRb};

use crate::audio::decoder::{open_decoder, AudioSourceDecoder};
use crate::audio::dsp::resampler::resolve_target_sample_rate;
use crate::audio::dsp::DspPipeline;
use crate::audio::output::device_monitor::{DeviceMonitor, DeviceNotification};
use crate::audio::output::wasapi_out::{
    list_output_devices, negotiate_format, open_device, probe_device_exclusive_rates,
    run_wasapi_render_loop, RtControl,
};
use crate::audio::output::{AudioDeviceInfo, StreamExitReason};
use crate::audio::signal_path::SignalPath;
use crate::audio::types::{
    AudioConfig, AudioEngineEvent, AudioError, AudioFormat, NoticeLevel, PlaybackState,
    TrackRequest, UpsamplingMode,
};

/// Size of the drop-oldest mono `f32` FFT tap buffer (~0.35s @ 48 kHz).
const FFT_RING_CAPACITY: usize = 16_384;

/// Commands sent lock-free from IPC/UI threads to the Decoder/DSP worker thread.
enum EngineCommand {
    Play(TrackRequest),
    PreloadNext(Option<TrackRequest>),
    Pause,
    Resume,
    Stop,
    SeekMs(u64),
    UpdateConfig(Box<AudioConfig>),
    Shutdown,
}

/// Thread-safe snapshot of current engine telemetry.
#[derive(Debug, Clone)]
pub struct EngineSnapshot {
    pub state: PlaybackState,
    pub position_ms: u64,
    pub sample_rate: u32,
    pub underrun_count: u64,
    pub current_format: Option<AudioFormat>,
    pub signal_path: Option<SignalPath>,
}

/// Shared read-only state mirrored for low-overhead polling from Tauri commands.
struct SharedTelemetry {
    state: Mutex<PlaybackState>,
    /// Lock-free mirror of playback state (`0 = Stopped`, `1 = Playing`, `2 = Paused`).
    state_atomic: AtomicU8,
    config: Mutex<AudioConfig>,
    current_format: Mutex<Option<AudioFormat>>,
    signal_path: Mutex<Option<SignalPath>>,
    active_sample_rate: AtomicU32,
    /// Seek offset in milliseconds (independent of upsampling ratio!).
    position_offset_ms: AtomicU64,
    rt: Arc<RtControl>,
    device_lost: AtomicBool,
}

impl SharedTelemetry {
    fn new(config: AudioConfig) -> Self {
        let vol_bits = config.shared_volume_linear.clamp(0.0, 1.0).to_bits();
        let rt = Arc::new(RtControl::default());
        rt.shared_volume_bits.store(vol_bits, Ordering::Relaxed);
        Self {
            state: Mutex::new(PlaybackState::Stopped),
            state_atomic: AtomicU8::new(0),
            config: Mutex::new(config),
            current_format: Mutex::new(None),
            signal_path: Mutex::new(None),
            active_sample_rate: AtomicU32::new(44_100),
            position_offset_ms: AtomicU64::new(0),
            rt,
            device_lost: AtomicBool::new(false),
        }
    }
}

/// Vesper's central native Rust Audio Engine.
pub struct AudioEngine {
    cmd_tx: Sender<EngineCommand>,
    event_rx: Receiver<AudioEngineEvent>,
    telemetry: Arc<SharedTelemetry>,
    fft_cons: Mutex<Option<HeapCons<f32>>>,
    worker_join: Option<JoinHandle<()>>,
    _device_monitor: DeviceMonitor,
}

impl AudioEngine {
    /// Creates and starts the audio engine with the supplied initial configuration.
    pub fn new(initial_config: AudioConfig) -> Self {
        let (cmd_tx, cmd_rx) = unbounded::<EngineCommand>();
        let (event_tx, event_rx) = bounded::<AudioEngineEvent>(256);
        let (dev_tx, dev_rx) = unbounded::<DeviceNotification>();

        let telemetry = Arc::new(SharedTelemetry::new(initial_config));
        let fft_rb = HeapRb::<f32>::new(FFT_RING_CAPACITY);
        let (fft_prod, fft_cons) = fft_rb.split();

        let worker_telemetry = Arc::clone(&telemetry);
        let worker_event_tx = event_tx.clone();
        let worker_join = thread::Builder::new()
            .name("vesper-decoder".to_owned())
            .spawn(move || {
                run_decoder_orchestrator(
                    cmd_rx,
                    dev_rx,
                    worker_event_tx,
                    worker_telemetry,
                    fft_prod,
                );
            })
            .ok();

        let device_monitor = DeviceMonitor::start(dev_tx);

        Self {
            cmd_tx,
            event_rx,
            telemetry,
            fft_cons: Mutex::new(Some(fft_cons)),
            worker_join,
            _device_monitor: device_monitor,
        }
    }

    /// Starts playback of the given track immediately.
    pub fn play_track(&self, req: TrackRequest) -> Result<(), AudioError> {
        self.cmd_tx
            .send(EngineCommand::Play(req))
            .map_err(|_| AudioError::InvalidState("audio engine thread stopped".to_owned()))
    }

    /// Pre-loads the next track for seamless gapless transitions.
    pub fn preload_next(&self, req: Option<TrackRequest>) -> Result<(), AudioError> {
        self.cmd_tx
            .send(EngineCommand::PreloadNext(req))
            .map_err(|_| AudioError::InvalidState("audio engine thread stopped".to_owned()))
    }

    /// Pauses playback cleanly without dropping hardware state.
    pub fn pause(&self) {
        let _ = self.cmd_tx.send(EngineCommand::Pause);
    }

    /// Resumes paused playback.
    pub fn resume(&self) {
        let _ = self.cmd_tx.send(EngineCommand::Resume);
    }

    /// Stops playback and releases the audio endpoint.
    pub fn stop(&self) {
        let _ = self.cmd_tx.send(EngineCommand::Stop);
    }

    /// Seeks to `position_ms` relative to the current track start.
    pub fn seek(&self, position_ms: u64) {
        let _ = self.cmd_tx.send(EngineCommand::SeekMs(position_ms));
    }

    /// Applies updated output/DSP settings (hot-reconfiguring stream if needed).
    pub fn update_config(&self, config: AudioConfig) -> Result<(), AudioError> {
        // Shared software volume updates lock-free instantly without restarting the stream.
        let vol_bits = config.shared_volume_linear.clamp(0.0, 1.0).to_bits();
        self.telemetry
            .rt
            .shared_volume_bits
            .store(vol_bits, Ordering::Relaxed);
        *self.telemetry.config.lock() = config.clone();
        self.cmd_tx
            .send(EngineCommand::UpdateConfig(Box::new(config)))
            .map_err(|_| AudioError::InvalidState("audio engine thread stopped".to_owned()))
    }

    /// Enumerates active Windows WASAPI output endpoints and their exclusive capabilities.
    pub fn list_devices(&self) -> Result<Vec<AudioDeviceInfo>, AudioError> {
        list_output_devices()
    }

    /// Returns a cloned receiver for engine events (state, track change, signal path, device lost).
    pub fn subscribe_events(&self) -> Receiver<AudioEngineEvent> {
        self.event_rx.clone()
    }

    /// Takes ownership of the lock-free FFT mono tap consumer for a dedicated FFT thread.
    pub fn take_fft_consumer(&self) -> Option<HeapCons<f32>> {
        self.fft_cons.lock().take()
    }

    /// Lock-free check indicating whether playback is currently active.
    pub fn is_playing(&self) -> bool {
        self.telemetry.state_atomic.load(Ordering::Acquire) == 1
    }

    /// Lock-free read of the currently active output sample rate in Hz.
    pub fn active_sample_rate(&self) -> u32 {
        self.telemetry.active_sample_rate.load(Ordering::Relaxed)
    }

    /// Current playback state.
    pub fn state(&self) -> PlaybackState {
        *self.telemetry.state.lock()
    }

    /// Current active audio configuration.
    pub fn config(&self) -> AudioConfig {
        self.telemetry.config.lock().clone()
    }

    /// Current real-time Signal Path description.
    pub fn get_signal_path(&self) -> Option<SignalPath> {
        self.telemetry.signal_path.lock().clone()
    }

    /// Current playback position in milliseconds (accurate across all upsampling ratios).
    pub fn position_ms(&self) -> u64 {
        let sr = self.telemetry.active_sample_rate.load(Ordering::Relaxed).max(1) as u64;
        let offset_ms = self.telemetry.position_offset_ms.load(Ordering::Relaxed);
        let played = self.telemetry.rt.played_frames.load(Ordering::Relaxed);
        offset_ms.saturating_add((played * 1000) / sr)
    }

    /// Number of hardware buffer underruns observed since engine start.
    pub fn underrun_count(&self) -> u64 {
        self.telemetry.rt.underrun_count.load(Ordering::Relaxed)
    }

    /// Returns a lightweight telemetry snapshot.
    pub fn snapshot(&self) -> EngineSnapshot {
        EngineSnapshot {
            state: self.state(),
            position_ms: self.position_ms(),
            sample_rate: self.telemetry.active_sample_rate.load(Ordering::Relaxed),
            underrun_count: self.underrun_count(),
            current_format: self.telemetry.current_format.lock().clone(),
            signal_path: self.get_signal_path(),
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(EngineCommand::Shutdown);
        if let Some(handle) = self.worker_join.take() {
            let _ = handle.join();
        }
    }
}

/// Active decoding + WASAPI output session state owned exclusively by the Decoder/DSP thread.
struct ActiveSession {
    req: TrackRequest,
    decoder: Box<dyn AudioSourceDecoder>,
    dsp: DspPipeline,
    audio_prod: ringbuf::HeapProd<u8>,
    render_join: Option<JoinHandle<StreamExitReason>>,
    device_id: String,
}

impl ActiveSession {
    fn stop_render(&mut self, rt: &Arc<RtControl>) -> Option<StreamExitReason> {
        rt.stop.store(true, Ordering::Release);
        self.render_join.take().and_then(|j| j.join().ok())
    }
}

fn run_decoder_orchestrator(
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
                    reason: "DAC disconnected — playback paused".to_owned(),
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
                EngineCommand::Play(req) => {
                    if let Some(mut s) = session.take() {
                        let _ = s.stop_render(&telemetry.rt);
                    }
                    preloaded_next = None;
                    match open_session(req, None, &config, &telemetry, &event_tx) {
                        Ok(s) => {
                            session = Some(s);
                            set_state(&telemetry, &event_tx, PlaybackState::Playing);
                        }
                        Err(e) => {
                            set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                            let _ = event_tx.try_send(AudioEngineEvent::Error {
                                message: e.to_string(),
                            });
                        }
                    }
                }
                EngineCommand::PreloadNext(maybe_req) => {
                    preloaded_next = maybe_req.and_then(|r| {
                        open_decoder(&r, config.dsd_mode)
                            .ok()
                            .map(|dec| (r, dec))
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
                        };
                        let _ = old.stop_render(&telemetry.rt);
                        dec = old.decoder;
                        let target_frame = (ms * sr as u64) / 1000;
                        let landed = dec.seek(target_frame).unwrap_or(target_frame);
                        let landed_ms = (landed * 1000) / sr.max(1) as u64;
                        telemetry
                            .position_offset_ms
                            .store(landed_ms, Ordering::Relaxed);
                        telemetry.rt.played_frames.store(0, Ordering::Relaxed);
                        match open_session(req, Some(dec), &config, &telemetry, &event_tx) {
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
                    let only_volume = old_cfg.device_id == config.device_id
                        && old_cfg.output_mode == config.output_mode
                        && old_cfg.buffer_ms == config.buffer_ms
                        && old_cfg.dsd_mode == config.dsd_mode
                        && old_cfg.dsp == config.dsp;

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
                        let existing_dec = if old_cfg.dsd_mode == config.dsd_mode {
                            let mut dec = active.decoder;
                            let target_frame = (cur_ms * dec.format().sample_rate as u64) / 1000;
                            let _ = dec.seek(target_frame);
                            Some(dec)
                        } else {
                            None
                        };
                        match open_session(req, existing_dec, &config, &telemetry, &event_tx) {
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
            if let Some(StreamExitReason::DeviceLost { device_id, reason }) = reason {
                set_state(&telemetry, &event_tx, PlaybackState::Paused);
                let _ = event_tx.try_send(AudioEngineEvent::DeviceLost { device_id, reason });
            } else if let Some(StreamExitReason::Error(msg)) = reason {
                set_state(&telemetry, &event_tx, PlaybackState::Stopped);
                let _ = event_tx.try_send(AudioEngineEvent::Error { message: msg });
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
                        && next_dec.is_dop() == active.decoder.is_dop();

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
                        if let Some(mut old) = session.take() {
                            if let Some(j) = old.render_join.take() {
                                let _ = j.join();
                            }
                        }
                        telemetry.rt.drain_before_exit.store(false, Ordering::Release);
                        match open_session(next_req, Some(next_dec), &config, &telemetry, &event_tx)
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
                    if let Some(mut old) = session.take() {
                        if let Some(j) = old.render_join.take() {
                            let _ = j.join();
                        }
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

fn open_session(
    req: TrackRequest,
    existing_decoder: Option<Box<dyn AudioSourceDecoder>>,
    config: &AudioConfig,
    telemetry: &Arc<SharedTelemetry>,
    event_tx: &Sender<AudioEngineEvent>,
) -> Result<ActiveSession, AudioError> {
    let decoder = match existing_decoder {
        Some(d) => d,
        None => open_decoder(&req, config.dsd_mode)?,
    };
    let source_fmt = decoder.format().clone();
    let is_dop = decoder.is_dop();

    let (device, device_id, device_name) = open_device(config.device_id.as_deref())?;

    // Only probe the active DAC's exclusive rates when upsampling is enabled.
    let (target_rate, rate_notice) = if is_dop || config.dsp.upsampling == UpsamplingMode::Off {
        (source_fmt.sample_rate, None)
    } else {
        let device_rates = probe_device_exclusive_rates(&device);
        resolve_target_sample_rate(source_fmt.sample_rate, config.dsp.upsampling, &device_rates)
    };
    if let Some(msg) = rate_notice {
        let _ = event_tx.try_send(AudioEngineEvent::Notice {
            level: NoticeLevel::Warning,
            message: msg,
        });
    }

    let negotiated = negotiate_format(
        &device,
        &device_id,
        &device_name,
        target_rate,
        source_fmt.bit_depth,
        source_fmt.channels,
        is_dop,
        config.output_mode,
    )?;

    if let Some(msg) = &negotiated.notice {
        let _ = event_tx.try_send(AudioEngineEvent::Notice {
            level: NoticeLevel::Warning,
            message: msg.clone(),
        });
    }

    let effective_target_rate = negotiated.wire.sample_rate;
    let dsp = DspPipeline::new(
        &source_fmt,
        &req,
        config,
        effective_target_rate,
        negotiated.wire,
        negotiated.actual_mode,
    )?;

    let signal_path = SignalPath::build(
        &source_fmt,
        config,
        effective_target_rate,
        negotiated.wire,
        &negotiated.device_name,
        negotiated.actual_mode,
        dsp.is_bypass_active(),
    );

    // Allocate generous lock-free SPSC ring buffer (~600 ms minimum) so even 384 kHz
    // upsampling stays deeply cushioned against OS scheduler jitter and disk latency.
    let rb_ms = config.buffer_ms.max(600) as usize;
    let block_align = negotiated.wire.block_align().max(1);
    let rb_bytes = ((negotiated.wire.sample_rate as usize * rb_ms) / 1000) * block_align;
    let rb = HeapRb::<u8>::new(rb_bytes.max(65_536));
    let (mut audio_prod, mut audio_cons) = rb.split();

    let mut decoder = decoder;
    let mut dsp = dsp;

    // Pre-fill ~150 ms of decoded/resampled wire audio BEFORE opening the WASAPI stream
    // so the hardware buffer primes cleanly with zero startup pop or underrun.
    let prefill_target_bytes = ((negotiated.wire.sample_rate as usize * 150) / 1000) * block_align;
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
        .active_sample_rate
        .store(negotiated.wire.sample_rate, Ordering::Relaxed);
    telemetry.device_lost.store(false, Ordering::Release);

    *telemetry.current_format.lock() = Some(source_fmt.clone());
    *telemetry.signal_path.lock() = Some(signal_path.clone());

    let _ = event_tx.try_send(AudioEngineEvent::TrackStarted {
        path: req.path.clone(),
        format: source_fmt,
    });
    let _ = event_tx.try_send(AudioEngineEvent::SignalPathUpdated { signal_path });

    let rt_clone = Arc::clone(&telemetry.rt);
    let negotiated_clone = negotiated.clone();
    let buffer_ms = config.buffer_ms;

    // `wasapi::Device` wraps an `IMMDevice` COM pointer; re-open cleanly by ID inside the RT MTA thread.
    let thread_device_id = device_id.clone();
    let render_join = thread::Builder::new()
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
        .map_err(|e| AudioError::Output(format!("failed to spawn RT audio thread: {e}")))?;

    Ok(ActiveSession {
        req,
        decoder,
        dsp,
        audio_prod,
        render_join: Some(render_join),
        device_id,
    })
}

fn push_all_blocking(
    prod: &mut ringbuf::HeapProd<u8>,
    mut bytes: &[u8],
    block_align: usize,
    rt: &Arc<RtControl>,
) {
    let align = block_align.max(1);
    // Only push strictly frame-aligned multiples so channels can never shift on underrun.
    let aligned_total = (bytes.len() / align) * align;
    bytes = &bytes[..aligned_total];
    while !bytes.is_empty() && !rt.stop.load(Ordering::Acquire) {
        let aligned_vacant = (prod.vacant_len() / align) * align;
        if aligned_vacant == 0 {
            thread::sleep(Duration::from_millis(1));
            continue;
        }
        let take = bytes.len().min(aligned_vacant);
        let pushed = prod.push_slice(&bytes[..take]);
        if pushed == 0 {
            thread::sleep(Duration::from_millis(1));
        } else {
            bytes = &bytes[pushed..];
        }
    }
}

fn set_state(
    telemetry: &Arc<SharedTelemetry>,
    event_tx: &Sender<AudioEngineEvent>,
    state: PlaybackState,
) {
    let code = match state {
        PlaybackState::Stopped => 0,
        PlaybackState::Playing => 1,
        PlaybackState::Paused => 2,
    };
    telemetry.state_atomic.store(code, Ordering::Release);
    *telemetry.state.lock() = state;
    let _ = event_tx.try_send(AudioEngineEvent::StateChanged { state });
}
