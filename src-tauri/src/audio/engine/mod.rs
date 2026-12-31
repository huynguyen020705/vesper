//! Multi-threaded lock-free AudioEngine orchestrator with gapless pre-loading
//! and automatic sample-rate / bit-depth switching.

mod orchestrator;
mod session;

use self::orchestrator::run_decoder_orchestrator;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use parking_lot::{Condvar, Mutex};
use ringbuf::traits::Split;
use ringbuf::{HeapCons, HeapRb};

use crate::audio::dsp::DspLiveHandles;
use crate::audio::output::asio_out::{list_asio_devices, open_asio_control_panel};
use crate::audio::output::device_monitor::{DeviceMonitor, DeviceNotification};
use crate::audio::output::wasapi_out::{list_output_devices, RtControl};
use crate::audio::output::AudioDeviceInfo;
use crate::audio::signal_path::SignalPath;
use crate::audio::types::{
    AudioConfig, AudioEngineEvent, AudioError, AudioFormat, ClipTelemetry, OutputMode,
    PlaybackState, TrackRequest,
};

/// Size of the drop-oldest mono `f32` FFT tap buffer (~0.35s @ 48 kHz).
const FFT_RING_CAPACITY: usize = 16_384;

/// Commands sent lock-free from IPC/UI threads to the Decoder/DSP worker thread.
pub(super) enum EngineCommand {
    Play {
        req: TrackRequest,
        generation: u64,
        start_ms: u64,
    },
    PreloadNext(Option<TrackRequest>),
    Pause,
    Resume,
    Stop,
    SeekMs(u64),
    UpdateConfig(Box<AudioConfig>),
    RefreshSignalPath,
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
pub(super) struct SharedTelemetry {
    pub(super) state: Mutex<PlaybackState>,
    /// Condition variable signaled whenever `state` or `shutdown` changes (for idle-sleeping threads).
    pub(super) state_cvar: Condvar,
    /// Set during `AudioEngine::drop` so idle-sleeping observers exit cleanly.
    pub(super) shutdown: AtomicBool,
    /// Lock-free mirror of playback state (`0 = Stopped`, `1 = Playing`, `2 = Paused`).
    pub(super) state_atomic: AtomicU8,
    pub(super) config: Mutex<AudioConfig>,
    pub(super) current_format: Mutex<Option<AudioFormat>>,
    pub(super) signal_path: Mutex<Option<SignalPath>>,
    pub(super) active_sample_rate: AtomicU32,
    pub(super) fft_sample_rate: AtomicU32,
    /// Seek offset in milliseconds (independent of upsampling ratio!).
    pub(super) position_offset_ms: AtomicU64,
    /// Wire frame index at which the currently audible track began (for ringbuf-aligned gapless transitions).
    pub(super) track_start_wire_frame: AtomicU64,
    /// Monotonic counter incremented synchronously on every `play_track` request.
    pub(super) playback_generation: AtomicU64,
    /// Generation currently bound to the live render thread / telemetry counters.
    pub(super) active_generation: AtomicU64,
    pub(super) rt: Arc<RtControl>,
    pub(super) dsp_live: DspLiveHandles,
    pub(super) device_lost: AtomicBool,
}

impl SharedTelemetry {
    fn new(config: AudioConfig) -> Self {
        let vol_bits = config.shared_volume_linear.clamp(0.0, 1.0).to_bits();
        let ex_vol_bits = config.exclusive_volume_linear.clamp(0.0, 1.0).to_bits();
        let rt = Arc::new(RtControl::default());
        rt.shared_volume_bits.store(vol_bits, Ordering::Relaxed);
        let dsp_live = DspLiveHandles::default();
        dsp_live
            .exclusive_volume_bits
            .store(ex_vol_bits, Ordering::Relaxed);
        Self {
            state: Mutex::new(PlaybackState::Stopped),
            state_cvar: Condvar::new(),
            shutdown: AtomicBool::new(false),
            state_atomic: AtomicU8::new(0),
            config: Mutex::new(config),
            current_format: Mutex::new(None),
            signal_path: Mutex::new(None),
            active_sample_rate: AtomicU32::new(44_100),
            fft_sample_rate: AtomicU32::new(44_100),
            position_offset_ms: AtomicU64::new(0),
            track_start_wire_frame: AtomicU64::new(0),
            playback_generation: AtomicU64::new(0),
            active_generation: AtomicU64::new(0),
            rt,
            dsp_live,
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

    /// Starts playback of the given track immediately from frame 0.
    pub fn play_track(&self, req: TrackRequest) -> Result<(), AudioError> {
        self.play_track_at(req, 0)
    }

    /// Starts playback of the given track starting at `start_ms` (seeking before ringbuf pre-fill).
    pub fn play_track_at(&self, req: TrackRequest, start_ms: u64) -> Result<(), AudioError> {
        let generation = self
            .telemetry
            .playback_generation
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        self.telemetry
            .position_offset_ms
            .store(start_ms, Ordering::Release);
        self.telemetry
            .track_start_wire_frame
            .store(0, Ordering::Release);
        self.telemetry.rt.played_frames.store(0, Ordering::Release);
        self.cmd_tx
            .send(EngineCommand::Play {
                req,
                generation,
                start_ms,
            })
            .map_err(|_| AudioError::InvalidState("audio engine thread stopped".to_owned()))
    }

    /// Blocks on the engine state condition variable while playback is not active.
    /// Returns `false` if the engine is shutting down, or `true` once state is `Playing`.
    pub fn wait_while_not_playing(&self) -> bool {
        let mut guard = self.telemetry.state.lock();
        while *guard != PlaybackState::Playing {
            if self.telemetry.shutdown.load(Ordering::Acquire) {
                return false;
            }
            self.telemetry.state_cvar.wait(&mut guard);
        }
        !self.telemetry.shutdown.load(Ordering::Acquire)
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
        // Shared & 64-bit exclusive software volumes update lock-free instantly.
        let vol_bits = config.shared_volume_linear.clamp(0.0, 1.0).to_bits();
        self.telemetry
            .rt
            .shared_volume_bits
            .store(vol_bits, Ordering::Relaxed);
        let ex_vol_bits = config.exclusive_volume_linear.clamp(0.0, 1.0).to_bits();
        self.telemetry
            .dsp_live
            .exclusive_volume_bits
            .store(ex_vol_bits, Ordering::Relaxed);
        *self.telemetry.config.lock() = config.clone();
        self.cmd_tx
            .send(EngineCommand::UpdateConfig(Box::new(config)))
            .map_err(|_| AudioError::InvalidState("audio engine thread stopped".to_owned()))
    }

    /// Updates live shared-mode software volume atomic without rewriting `config.json` or
    /// sending an `UpdateConfig` command to the decoder thread.
    pub fn set_shared_volume_live(&self, linear: f32) {
        let clamped = linear.clamp(0.0, 1.0);
        self.telemetry
            .rt
            .shared_volume_bits
            .store(clamped.to_bits(), Ordering::Relaxed);
        self.telemetry.config.lock().shared_volume_linear = clamped;
    }

    /// Updates live 64-bit exclusive software volume atomic without disturbing playback.
    pub fn set_exclusive_volume_live(&self, linear: f32) {
        let clamped = linear.clamp(0.0, 1.0);
        self.telemetry
            .dsp_live
            .exclusive_volume_bits
            .store(clamped.to_bits(), Ordering::Relaxed);
        self.telemetry.config.lock().exclusive_volume_linear = clamped;
    }

    /// Rebuilds and emits `SignalPathUpdated` on the active session without interrupting playback.
    pub fn refresh_signal_path(&self) {
        let _ = self.cmd_tx.send(EngineCommand::RefreshSignalPath);
    }

    /// Returns the current lock-free peak dBFS and clipping sample count.
    pub fn clip_telemetry(&self) -> ClipTelemetry {
        ClipTelemetry {
            clip_count: self.telemetry.dsp_live.clip_count.load(Ordering::Relaxed),
            peak_dbfs: f32::from_bits(
                self.telemetry
                    .dsp_live
                    .peak_dbfs_bits
                    .load(Ordering::Relaxed),
            ),
        }
    }

    /// Resets the cumulative clip counter and peak-hold meter.
    pub fn reset_clip_counter(&self) -> ClipTelemetry {
        self.telemetry.dsp_live.clip_count.store(0, Ordering::Relaxed);
        self.telemetry
            .dsp_live
            .peak_dbfs_bits
            .store((-120.0_f32).to_bits(), Ordering::Relaxed);
        self.clip_telemetry()
    }

    /// Opens the vendor control panel dialog for the specified (or configured) ASIO driver.
    pub fn open_asio_panel(&self, device_id: Option<&str>, hwnd: isize) -> Result<(), AudioError> {
        let target = device_id
            .map(ToOwned::to_owned)
            .or_else(|| self.config().asio_device_id)
            .or_else(|| list_asio_devices().into_iter().next().map(|d| d.id))
            .ok_or_else(|| AudioError::Output("no ASIO drivers installed".to_owned()))?;
        open_asio_control_panel(&target, hwnd)
    }

    /// Enumerates active Windows WASAPI output endpoints and registered ASIO drivers.
    pub fn list_devices(&self) -> Result<Vec<AudioDeviceInfo>, AudioError> {
        let mut devices = list_output_devices()?;
        devices.extend(list_asio_devices());
        Ok(devices)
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

    /// Lock-free check indicating whether the audio engine is shutting down.
    pub fn is_shutdown(&self) -> bool {
        self.telemetry.shutdown.load(Ordering::Acquire)
    }

    /// Lock-free read of the currently active output sample rate in Hz.
    pub fn active_sample_rate(&self) -> u32 {
        self.telemetry.active_sample_rate.load(Ordering::Relaxed)
    }

    /// Lock-free read of the actual sample rate feeding the mono FFT tap ring buffer.
    pub fn fft_sample_rate(&self) -> u32 {
        self.telemetry.fft_sample_rate.load(Ordering::Relaxed)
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

    /// Current playback position in milliseconds (accurate across all upsampling ratios
    /// and ringbuf-aligned gapless transitions).
    pub fn position_ms(&self) -> u64 {
        if self.telemetry.active_generation.load(Ordering::Acquire)
            != self.telemetry.playback_generation.load(Ordering::Acquire)
        {
            return 0;
        }
        let sr = self.telemetry.active_sample_rate.load(Ordering::Relaxed).max(1) as u64;
        let offset_ms = self.telemetry.position_offset_ms.load(Ordering::Acquire);
        let start_frame = self.telemetry.track_start_wire_frame.load(Ordering::Acquire);
        let played = self.telemetry.rt.played_frames.load(Ordering::Acquire);
        offset_ms.saturating_add((played.saturating_sub(start_frame) * 1000) / sr)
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
        self.telemetry.shutdown.store(true, Ordering::Release);
        self.telemetry.state_cvar.notify_all();
        let _ = self.cmd_tx.send(EngineCommand::Shutdown);
        if let Some(handle) = self.worker_join.take() {
            let _ = handle.join();
        }
    }
}

/// Deferred gapless boundary emitted when the render thread actually reaches `boundary_wire_frame`.
pub(super) struct PendingGaplessBoundary {
    pub(super) boundary_wire_frame: u64,
    pub(super) finished_req: TrackRequest,
    pub(super) finished_path: PathBuf,
    pub(super) next_path: PathBuf,
    pub(super) next_format: AudioFormat,
    pub(super) next_signal_path: SignalPath,
}

/// Active decoding + output backend session owned exclusively by the Decoder/DSP thread.
pub(super) struct ActiveSession {
    pub(super) req: TrackRequest,
    pub(super) decoder: Box<dyn crate::audio::decoder::AudioSourceDecoder>,
    pub(super) dsp: crate::audio::dsp::DspPipeline,
    pub(super) audio_prod: ringbuf::HeapProd<u8>,
    pub(super) render_join: Option<JoinHandle<crate::audio::output::StreamExitReason>>,
    pub(super) device_id: String,
    pub(super) device_name: String,
    pub(super) actual_mode: OutputMode,
    pub(super) ram_cached_bytes: Option<usize>,
    /// Cumulative wire frames pushed into `audio_prod` for this render session.
    pub(super) pushed_wire_frames: u64,
    /// Queued same-format gapless boundaries awaiting playback by the render thread.
    pub(super) pending_boundaries: VecDeque<PendingGaplessBoundary>,
}

impl ActiveSession {
    pub(super) fn stop_render(
        &mut self,
        rt: &Arc<RtControl>,
    ) -> Option<crate::audio::output::StreamExitReason> {
        rt.stop.store(true, Ordering::Release);
        self.render_join.take().and_then(|j| j.join().ok())
    }
}

pub(super) fn set_state(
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
    {
        *telemetry.state.lock() = state;
    }
    telemetry.state_cvar.notify_all();
    let _ = event_tx.try_send(AudioEngineEvent::StateChanged { state });
}
