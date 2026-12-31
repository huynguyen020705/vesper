//! WASAPI Exclusive (Event-Driven) and Shared Mode renderer.
//!
//! Real-time guarantees inside [`run_wasapi_render_loop`]:
//! - Zero heap allocations after `staging` buffer pre-allocation.
//! - Zero mutex locks inside the render loop (only atomics & lock-free `ringbuf`).
//! - Windows MMCSS `"Pro Audio"` thread priority with RAII cleanup.
//! - Clean detection of `AUDCLNT_E_DEVICE_INVALIDATED` for USB DAC hot-unplug recovery.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;

use ringbuf::traits::{Consumer, Observer};
use ringbuf::HeapCons;
use wasapi::{
    initialize_mta, AudioClient, Device, DeviceEnumerator, Direction, Role, SampleType,
    StreamMode, WaveFormat,
};
use windows::core::w;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Media::Audio::{AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_DEVICE_IN_USE};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};

use crate::audio::output::{
    endpoint_volume, AudioDeviceBackend, AudioDeviceInfo, NegotiatedFormat, StreamExitReason,
};
use crate::audio::types::{AudioError, OutputMode, StreamFormatDescriptor};

/// Standard audiophile sample rates probed against each endpoint for Exclusive mode (up to 768 kHz).
pub const STANDARD_PROBE_RATES: &[u32] = &[
    44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000, 705_600, 768_000,
];

/// Fixed session GUID identifying Vesper in the Windows Volume Mixer.
const VESPER_SESSION_GUID: wasapi::GUID =
    wasapi::GUID::from_u128(0x7E5A_2190_4C8B_4B61_9F0E_D81C_A4E3_5101);

/// RAII guard registering the calling thread with Windows MMCSS `"Pro Audio"`.
pub struct MmcssGuard {
    handle: Option<HANDLE>,
}

impl MmcssGuard {
    /// Elevates the calling thread for low-latency audio rendering.
    pub fn enter_pro_audio() -> Self {
        let mut task_index = 0u32;
        // SAFETY: Passing a static UTF-16 task name `"Pro Audio"` and valid stack pointer.
        let handle = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task_index) }
            .ok();
        Self { handle }
    }
}

impl Drop for MmcssGuard {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            // SAFETY: Handle came directly from `AvSetMmThreadCharacteristicsW` and is dropped once.
            unsafe {
                let _ = AvRevertMmThreadCharacteristics(h);
            }
        }
    }
}

/// Shared atomic control block read lock-free by the Real-Time WASAPI Output Thread.
pub struct RtControl {
    pub stop: AtomicBool,
    pub reconfigure: AtomicBool,
    pub paused: AtomicBool,
    pub drain_before_exit: AtomicBool,
    /// Linear software volume (`f32::to_bits()`) applied ONLY in Shared mode.
    pub shared_volume_bits: AtomicU32,
    /// Total output frames submitted to the WASAPI render client for the current track.
    pub played_frames: AtomicU64,
    /// Number of buffer underrun events detected during playback.
    pub underrun_count: AtomicU64,
    /// Total silent frames inserted due to buffer underruns (excluding drain-at-EOF).
    pub underrun_frames: AtomicU64,
}

impl Default for RtControl {
    fn default() -> Self {
        Self {
            stop: AtomicBool::new(false),
            reconfigure: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            drain_before_exit: AtomicBool::new(false),
            shared_volume_bits: AtomicU32::new(1.0_f32.to_bits()),
            played_frames: AtomicU64::new(0),
            underrun_count: AtomicU64::new(0),
            underrun_frames: AtomicU64::new(0),
        }
    }
}

/// Process-wide cache of probed exclusive sample rates keyed by WASAPI endpoint ID.
fn device_rate_cache() -> &'static Mutex<HashMap<String, Vec<u32>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Vec<u32>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Clears cached WASAPI exclusive sample-rate probes after any hot-plug or state change.
pub fn invalidate_device_rate_cache() {
    device_rate_cache().lock().clear();
}

/// Returns cached exclusive sample rates for `device_id`, probing hardware once on cache miss.
pub fn probe_device_exclusive_rates_cached(device: &Device, device_id: &str) -> Vec<u32> {
    if !device_id.is_empty()
        && let Some(hit) = device_rate_cache().lock().get(device_id)
    {
        return hit.clone();
    }
    let rates = probe_device_exclusive_rates(device);
    if !device_id.is_empty() {
        device_rate_cache()
            .lock()
            .insert(device_id.to_owned(), rates.clone());
    }
    rates
}

/// Enumerates active Windows render devices and probes supported exclusive sample rates.
pub fn list_output_devices() -> Result<Vec<AudioDeviceInfo>, AudioError> {
    let _ = initialize_mta();
    let enumerator = DeviceEnumerator::new()
        .map_err(|e| AudioError::Output(format!("WASAPI enumerator init failed: {e}")))?;

    let default_id = enumerator
        .get_default_device_for_role(Direction::Render, Role::Console)
        .ok()
        .and_then(|d| d.get_id().ok());

    let collection = enumerator
        .get_device_collection(Direction::Render)
        .map_err(|e| AudioError::Output(format!("failed to enumerate render devices: {e}")))?;

    let mut devices = Vec::new();
    for dev_res in &collection {
        let Ok(device) = dev_res else {
            continue;
        };
        let Ok(id) = device.get_id() else {
            continue;
        };
        let name = device
            .get_friendlyname()
            .unwrap_or_else(|_| "Unknown Audio Device".to_owned());
        let description = device.get_description().unwrap_or_default();
        let is_default = default_id.as_deref() == Some(id.as_str());

        let (mix_rate, mix_channels, supported_exclusive_rates) =
            probe_device_capabilities(&device, &id);
        let supports_hardware_volume = endpoint_volume::probe_hardware_volume_support(Some(&id));

        devices.push(AudioDeviceInfo {
            id,
            name,
            description,
            is_default,
            supported_exclusive_rates,
            mix_rate,
            mix_channels,
            backend: AudioDeviceBackend::Wasapi,
            supports_native_dsd: false,
            supports_hardware_volume,
        });
    }

    // Place the default device first for predictable UI ordering.
    devices.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.cmp(&b.name)));
    Ok(devices)
}

/// Probes the standard exclusive sample rates supported by a single WASAPI render device.
pub fn probe_device_exclusive_rates(device: &Device) -> Vec<u32> {
    let Ok(client) = device.get_iaudioclient() else {
        return Vec::new();
    };
    let mut rates = Vec::new();
    for &rate in STANDARD_PROBE_RATES {
        let candidates = [
            WaveFormat::new(32, 24, SampleType::Int, rate as usize, 2, None),
            WaveFormat::new(32, 32, SampleType::Int, rate as usize, 2, None),
            WaveFormat::new(24, 24, SampleType::Int, rate as usize, 2, None),
            WaveFormat::new(16, 16, SampleType::Int, rate as usize, 2, None),
            WaveFormat::new(32, 32, SampleType::Float, rate as usize, 2, None),
        ];
        if candidates
            .iter()
            .any(|fmt| client.is_supported_exclusive_with_quirks(fmt).is_ok())
        {
            rates.push(rate);
        }
    }
    rates
}

/// Probes the device mix format and standard exclusive sample rates safely (cached by ID).
fn probe_device_capabilities(device: &Device, device_id: &str) -> (u32, u16, Vec<u32>) {
    let Ok(client) = device.get_iaudioclient() else {
        return (48_000, 2, Vec::new());
    };
    let (mix_rate, mix_channels) = match client.get_mixformat() {
        Ok(mf) => (mf.get_samplespersec(), mf.get_nchannels()),
        Err(_) => (48_000, 2),
    };
    (
        mix_rate,
        mix_channels,
        probe_device_exclusive_rates_cached(device, device_id),
    )
}

/// Opens a device by explicit endpoint ID or falls back to the system default render device.
pub fn open_device(device_id: Option<&str>) -> Result<(Device, String, String), AudioError> {
    let _ = initialize_mta();
    let enumerator = DeviceEnumerator::new()
        .map_err(|e| AudioError::Output(format!("WASAPI enumerator init failed: {e}")))?;

    let device = match device_id {
        Some(id) if !id.is_empty() => enumerator
            .get_device(id)
            .map_err(|e| AudioError::DeviceLost(format!("endpoint {id} unavailable: {e}")))?,
        _ => enumerator
            .get_default_device_for_role(Direction::Render, Role::Console)
            .map_err(|e| AudioError::Output(format!("no default audio device: {e}")))?,
    };

    let id = device
        .get_id()
        .map_err(|e| AudioError::Output(format!("failed to read device ID: {e}")))?;
    let name = device
        .get_friendlyname()
        .unwrap_or_else(|_| "Audio Output".to_owned());
    Ok((device, id, name))
}

/// Probes whether `device` accepts bit-exact 24/32-bit integer DoP v1.1 in WASAPI Exclusive mode
/// at `dop_rate`. Returns `Ok(None)` cleanly (without Shared fallback) when unsupported.
pub fn negotiate_exclusive_dop(
    device: &Device,
    device_id: &str,
    device_name: &str,
    dop_rate: u32,
    channels: u16,
) -> Result<Option<NegotiatedFormat>, AudioError> {
    let client = device
        .get_iaudioclient()
        .map_err(|e| AudioError::Output(format!("failed to activate IAudioClient: {e}")))?;
    let Some(fmt) = try_find_exclusive_format(&client, dop_rate, 24, channels, true) else {
        return Ok(None);
    };
    let wire = wave_format_to_descriptor(&fmt, true);
    Ok(Some(NegotiatedFormat {
        device_id: device_id.to_owned(),
        device_name: device_name.to_owned(),
        actual_mode: OutputMode::WasapiExclusive,
        wire,
        wave_format: fmt,
        notice: None,
    }))
}

/// Negotiates the best supported wire format for the requested sample rate, bit depth, and mode.
#[allow(clippy::too_many_arguments)]
pub fn negotiate_format(
    device: &Device,
    device_id: &str,
    device_name: &str,
    desired_rate: u32,
    desired_bits: u16,
    channels: u16,
    is_dop: bool,
    requested_mode: OutputMode,
) -> Result<NegotiatedFormat, AudioError> {
    let client = device
        .get_iaudioclient()
        .map_err(|e| AudioError::Output(format!("failed to activate IAudioClient: {e}")))?;

    if requested_mode == OutputMode::WasapiExclusive {
        if let Some(fmt) =
            try_find_exclusive_format(&client, desired_rate, desired_bits, channels, is_dop)
        {
            let wire = wave_format_to_descriptor(&fmt, is_dop);
            return Ok(NegotiatedFormat {
                device_id: device_id.to_owned(),
                device_name: device_name.to_owned(),
                actual_mode: OutputMode::WasapiExclusive,
                wire,
                wave_format: fmt,
                notice: None,
            });
        }

        // Fall back safely to Shared mode if the DAC rejects all exclusive candidates.
        let mix_fmt = client
            .get_mixformat()
            .map_err(|e| AudioError::Output(format!("shared mix format unavailable: {e}")))?;
        let wire = wave_format_to_descriptor(&mix_fmt, false);
        let notice = Some(format!(
            "WASAPI Exclusive unavailable on {device_name} — fell back to Shared mode ({:.1} kHz)",
            wire.sample_rate as f64 / 1000.0
        ));
        return Ok(NegotiatedFormat {
            device_id: device_id.to_owned(),
            device_name: device_name.to_owned(),
            actual_mode: OutputMode::WasapiShared,
            wire,
            wave_format: mix_fmt,
            notice,
        });
    }

    // Shared mode always uses the Windows audio engine mix format so we control resampling quality.
    let mix_fmt = client
        .get_mixformat()
        .map_err(|e| AudioError::Output(format!("shared mix format unavailable: {e}")))?;
    let wire = wave_format_to_descriptor(&mix_fmt, false);
    Ok(NegotiatedFormat {
        device_id: device_id.to_owned(),
        device_name: device_name.to_owned(),
        actual_mode: OutputMode::WasapiShared,
        wire,
        wave_format: mix_fmt,
        notice: None,
    })
}

fn try_find_exclusive_format(
    client: &AudioClient,
    rate: u32,
    desired_bits: u16,
    channels: u16,
    is_dop: bool,
) -> Option<WaveFormat> {
    let primary_ch = channels.max(1) as usize;
    let r = rate as usize;

    let try_channels = |ch: usize| -> Option<WaveFormat> {
        let candidates: Vec<WaveFormat> = if is_dop {
            // DoP v1.1 requires bit-exact 24-bit integer transport (never float!).
            vec![
                WaveFormat::new(32, 24, SampleType::Int, r, ch, None),
                WaveFormat::new(24, 24, SampleType::Int, r, ch, None),
                WaveFormat::new(32, 32, SampleType::Int, r, ch, None),
            ]
        } else if desired_bits <= 16 {
            vec![
                WaveFormat::new(16, 16, SampleType::Int, r, ch, None),
                WaveFormat::new(32, 24, SampleType::Int, r, ch, None),
                WaveFormat::new(24, 24, SampleType::Int, r, ch, None),
                WaveFormat::new(32, 32, SampleType::Int, r, ch, None),
                WaveFormat::new(32, 32, SampleType::Float, r, ch, None),
            ]
        } else if desired_bits <= 24 {
            vec![
                WaveFormat::new(32, 24, SampleType::Int, r, ch, None),
                WaveFormat::new(24, 24, SampleType::Int, r, ch, None),
                WaveFormat::new(32, 32, SampleType::Int, r, ch, None),
                WaveFormat::new(32, 32, SampleType::Float, r, ch, None),
                WaveFormat::new(16, 16, SampleType::Int, r, ch, None),
            ]
        } else {
            vec![
                WaveFormat::new(32, 32, SampleType::Int, r, ch, None),
                WaveFormat::new(32, 24, SampleType::Int, r, ch, None),
                WaveFormat::new(24, 24, SampleType::Int, r, ch, None),
                WaveFormat::new(32, 32, SampleType::Float, r, ch, None),
                WaveFormat::new(16, 16, SampleType::Int, r, ch, None),
            ]
        };

        for fmt in candidates {
            if let Ok(accepted) = client.is_supported_exclusive_with_quirks(&fmt) {
                return Some(accepted);
            }
        }
        None
    };

    try_channels(primary_ch).or_else(|| {
        // Many USB/HD-Audio DACs reject 1-channel or multichannel Exclusive streams; retry stereo
        // so `DspPipeline::remix_channels_f64` can keep playback in Exclusive mode cleanly.
        if primary_ch != 2 {
            try_channels(2)
        } else {
            None
        }
    })
}

/// Converts a `wasapi::WaveFormat` to our engine-neutral [`StreamFormatDescriptor`].
pub fn wave_format_to_descriptor(fmt: &WaveFormat, is_dop: bool) -> StreamFormatDescriptor {
    let is_float = matches!(fmt.get_subformat(), Ok(SampleType::Float));
    let bits_per_sample = fmt.get_bitspersample();
    let valid_bits = fmt.get_validbitspersample();
    let valid_bits_per_sample = if valid_bits == 0 {
        bits_per_sample
    } else {
        valid_bits
    };
    StreamFormatDescriptor {
        sample_rate: fmt.get_samplespersec(),
        channels: fmt.get_nchannels(),
        bits_per_sample,
        valid_bits_per_sample,
        is_float,
        is_dop,
        is_native_dsd: false,
    }
}

/// Runs the event-driven WASAPI render loop on the dedicated Real-Time Output Thread.
///
/// Pre-allocates a single `staging` buffer before starting the stream, then performs
/// **zero heap allocations and zero mutex locks** inside the event loop.
pub fn run_wasapi_render_loop(
    device: &Device,
    negotiated: &NegotiatedFormat,
    buffer_ms: u32,
    cons: &mut HeapCons<u8>,
    rt: &Arc<RtControl>,
) -> StreamExitReason {
    let _ = initialize_mta();
    let _mmcss = MmcssGuard::enter_pro_audio();

    let mut client = match device.get_iaudioclient() {
        Ok(c) => c,
        Err(e) => {
            return classify_wasapi_error(&negotiated.device_id, &e);
        }
    };

    let desired_hns = (buffer_ms.clamp(10, 200) as i64) * 10_000;
    let (default_period, min_period) = client
        .get_device_period()
        .unwrap_or((100_000, 30_000));
    let target_hns = desired_hns.max(min_period).max(default_period);

    let stream_mode = match negotiated.actual_mode {
        OutputMode::WasapiExclusive => {
            let aligned = client
                .calculate_aligned_period_near(target_hns, Some(128), &negotiated.wave_format)
                .unwrap_or(target_hns);
            StreamMode::EventsExclusive { period_hns: aligned }
        }
        OutputMode::WasapiShared => StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: target_hns,
        },
        OutputMode::Asio => {
            return StreamExitReason::Error(
                "ASIO mode must be routed to asio_out::run_asio_render_loop".to_owned(),
            );
        }
    };

    // Retry briefly on transient AUDCLNT_E_DEVICE_IN_USE (0x8889000A) during hot switches.
    let mut init_err = None;
    let max_attempts = if negotiated.actual_mode == OutputMode::WasapiExclusive {
        4
    } else {
        1
    };
    for attempt in 0..max_attempts {
        match client.initialize_client(
            &negotiated.wave_format,
            Direction::Render,
            stream_mode,
            Some(VESPER_SESSION_GUID),
        ) {
            Ok(()) => {
                init_err = None;
                break;
            }
            Err(e) => {
                if is_device_in_use_error(&e) && attempt + 1 < max_attempts {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    init_err = Some(e);
                    continue;
                }
                init_err = Some(e);
                break;
            }
        }
    }
    if let Some(e) = init_err {
        return classify_wasapi_error(&negotiated.device_id, &e);
    }

    // Best-effort friendly session name in Windows Volume Mixer.
    if let Ok(session) = client.get_audiosessioncontrol() {
        let _ = session.set_display_name("Vesper");
    }

    let event_handle = match client.set_get_eventhandle() {
        Ok(h) => h,
        Err(e) => return classify_wasapi_error(&negotiated.device_id, &e),
    };

    let render_client = match client.get_audiorenderclient() {
        Ok(r) => r,
        Err(e) => return classify_wasapi_error(&negotiated.device_id, &e),
    };

    let hw_buffer_frames = match client.get_buffer_size() {
        Ok(sz) => sz as usize,
        Err(e) => return classify_wasapi_error(&negotiated.device_id, &e),
    };

    let block_align = negotiated.wire.block_align();
    let is_shared = negotiated.actual_mode == OutputMode::WasapiShared;
    let wire_desc = negotiated.wire;

    // Single pre-allocated staging buffer — NO allocations allowed below this line!
    let mut staging = vec![0u8; hw_buffer_frames.max(1) * block_align.max(1)];

    // Pre-prime the hardware buffer with silence (or DoP v1.1 silence) or initial ringbuf audio.
    let initial_bytes = hw_buffer_frames * block_align;
    let raw_popped = cons.pop_slice(&mut staging[..initial_bytes]);
    let popped = (raw_popped / block_align.max(1)) * block_align.max(1);
    let mut dop_phase = false;
    if wire_desc.is_dop && popped > 0 {
        sync_dop_phase(&staging[..popped], wire_desc, &mut dop_phase);
    }
    if popped < initial_bytes {
        fill_silence_or_dop(&mut staging[popped..initial_bytes], wire_desc, &mut dop_phase);
    }
    if is_shared {
        let vol = f32::from_bits(rt.shared_volume_bits.load(Ordering::Relaxed));
        apply_shared_volume_in_place(&mut staging[..initial_bytes], wire_desc, vol);
    }
    let _ = render_client.write_to_device(&staging[..initial_bytes], None);
    let initial_frames = (popped / block_align.max(1)) as u64;
    rt.played_frames.fetch_add(initial_frames, Ordering::Relaxed);

    if let Err(e) = client.start_stream() {
        return classify_wasapi_error(&negotiated.device_id, &e);
    }

    // ---- REAL-TIME RENDER LOOP (ZERO ALLOCATION, ZERO MUTEX) ----
    let mut draining_hw = false;
    let mut drain_started: Option<std::time::Instant> = None;
    let mut drain_remaining_frames: u64 = 0;

    let exit_reason = loop {
        if rt.stop.load(Ordering::Acquire) {
            break StreamExitReason::Stopped;
        }
        if rt.reconfigure.load(Ordering::Acquire) {
            break StreamExitReason::Reconfigure;
        }
        if draining_hw
            && drain_started.is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(250))
        {
            break StreamExitReason::Stopped;
        }

        // 50 ms wait ensures fast stop/seek responsiveness without busy-spinning.
        if let Err(e) = event_handle.wait_for_event(50) {
            // Timeouts are benign when idle, paused, or draining tail; only fail on real wait errors.
            if matches!(e, wasapi::WasapiError::EventTimeout) {
                if draining_hw && client.get_current_padding().unwrap_or(0) == 0 {
                    break StreamExitReason::Stopped;
                }
                continue;
            }
            break classify_wasapi_error(&negotiated.device_id, &e);
        }

        if rt.stop.load(Ordering::Acquire) {
            break StreamExitReason::Stopped;
        }
        if rt.reconfigure.load(Ordering::Acquire) {
            break StreamExitReason::Reconfigure;
        }

        let avail_frames = match client.get_available_space_in_frames() {
            Ok(f) => f as usize,
            Err(e) => break classify_wasapi_error(&negotiated.device_id, &e),
        };
        if avail_frames == 0 {
            continue;
        }

        let frames_to_write = avail_frames.min(hw_buffer_frames);
        let bytes_needed = frames_to_write * block_align;
        if bytes_needed > staging.len() {
            continue;
        }

        if draining_hw {
            drain_remaining_frames = drain_remaining_frames.saturating_sub(avail_frames as u64);
            let padding = client.get_current_padding().unwrap_or(0);
            if drain_remaining_frames == 0 || padding == 0 {
                break StreamExitReason::Stopped;
            }
            fill_silence_or_dop(&mut staging[..bytes_needed], wire_desc, &mut dop_phase);
            if let Err(e) = render_client.write_to_device(&staging[..bytes_needed], None) {
                break classify_wasapi_error(&negotiated.device_id, &e);
            }
            continue;
        }

        if rt.paused.load(Ordering::Acquire) {
            fill_silence_or_dop(&mut staging[..bytes_needed], wire_desc, &mut dop_phase);
            if let Err(e) = render_client.write_to_device(&staging[..bytes_needed], None) {
                break classify_wasapi_error(&negotiated.device_id, &e);
            }
            continue;
        }

        let raw_read = cons.pop_slice(&mut staging[..bytes_needed]);
        // Align down to whole audio frames before zero/DoP-filling to prevent channel swap.
        let read_bytes = (raw_read / block_align.max(1)) * block_align.max(1);
        if wire_desc.is_dop && read_bytes > 0 {
            sync_dop_phase(&staging[..read_bytes], wire_desc, &mut dop_phase);
        }
        if read_bytes < bytes_needed {
            fill_silence_or_dop(&mut staging[read_bytes..bytes_needed], wire_desc, &mut dop_phase);
            if rt.drain_before_exit.load(Ordering::Acquire) && cons.is_empty() {
                if is_shared {
                    let vol = f32::from_bits(rt.shared_volume_bits.load(Ordering::Relaxed));
                    apply_shared_volume_in_place(&mut staging[..bytes_needed], wire_desc, vol);
                }
                let _ = render_client.write_to_device(&staging[..bytes_needed], None);
                let real_frames = (read_bytes / block_align.max(1)) as u64;
                rt.played_frames.fetch_add(real_frames, Ordering::Relaxed);
                // Keep feeding silence until the hardware clocks out the final queued frames
                // (bounded at 250 ms) instead of truncating the last 10–50 ms via `stop_stream()`.
                draining_hw = true;
                drain_started = Some(std::time::Instant::now());
                drain_remaining_frames = client
                    .get_current_padding()
                    .map(|p| p as u64)
                    .unwrap_or(hw_buffer_frames as u64)
                    .max(real_frames)
                    .min(hw_buffer_frames as u64 * 2);
                if drain_remaining_frames == 0 {
                    break StreamExitReason::Stopped;
                }
                continue;
            }
            let missing_frames = ((bytes_needed - read_bytes) / block_align.max(1)) as u64;
            if missing_frames > 0 {
                rt.underrun_count.fetch_add(1, Ordering::Relaxed);
                rt.underrun_frames.fetch_add(missing_frames, Ordering::Relaxed);
            }
        }

        if is_shared {
            let vol = f32::from_bits(rt.shared_volume_bits.load(Ordering::Relaxed));
            apply_shared_volume_in_place(&mut staging[..bytes_needed], wire_desc, vol);
        }

        if let Err(e) = render_client.write_to_device(&staging[..bytes_needed], None) {
            break classify_wasapi_error(&negotiated.device_id, &e);
        }

        let real_frames = (read_bytes / block_align.max(1)) as u64;
        rt.played_frames.fetch_add(real_frames, Ordering::Relaxed);
    };

    let _ = client.stop_stream();
    exit_reason
}

/// Fills `buf` with PCM silence (`0x00`) or DoP v1.1 silence (alternating `0x05`/`0xFA`
/// markers + `0x69 0x69` DSD silence payload) with zero heap allocations.
#[inline]
pub fn fill_silence_or_dop(
    buf: &mut [u8],
    wire: StreamFormatDescriptor,
    dop_phase: &mut bool,
) {
    if !wire.is_dop {
        buf.fill(0);
        return;
    }
    let ch = wire.channels as usize;
    let bps = (wire.bits_per_sample as usize) / 8;
    let frame_bytes = ch.saturating_mul(bps);
    if ch == 0 || frame_bytes == 0 || !matches!(bps, 3 | 4) {
        buf.fill(0);
        return;
    }

    let mut frames = buf.chunks_exact_mut(frame_bytes);
    for frame in &mut frames {
        let marker = if *dop_phase { 0xFA_u8 } else { 0x05_u8 };
        *dop_phase = !*dop_phase;
        for sample in frame.chunks_exact_mut(bps) {
            if bps == 3 {
                // I24Packed LE: [LSB, MSB, marker]
                sample[0] = 0x69;
                sample[1] = 0x69;
                sample[2] = marker;
            } else {
                // I24In32 / I32 LE left-justified in top 24 bits: [pad, LSB, MSB, marker]
                sample[0] = 0x00;
                sample[1] = 0x69;
                sample[2] = 0x69;
                sample[3] = marker;
            }
        }
    }
    frames.into_remainder().fill(0);
}

/// Synchronizes `dop_phase` with the marker byte of the last complete DoP frame in `buf`
/// so subsequent silence frames continue alternating `0x05` / `0xFA` without repeating.
#[inline]
fn sync_dop_phase(buf: &[u8], wire: StreamFormatDescriptor, dop_phase: &mut bool) {
    let bps = (wire.bits_per_sample as usize) / 8;
    let frame_bytes = (wire.channels as usize).saturating_mul(bps);
    if frame_bytes == 0 || !matches!(bps, 3 | 4) || buf.len() < frame_bytes {
        return;
    }
    let last_frame_start = (buf.len() / frame_bytes - 1) * frame_bytes;
    let marker = buf[last_frame_start + bps - 1];
    match marker {
        0x05 => *dop_phase = true,  // next should be 0xFA
        0xFA => *dop_phase = false, // next should be 0x05
        _ => {}
    }
}

/// Applies shared-mode software volume scaling in place across float and integer PCM formats.
#[inline]
pub fn apply_shared_volume_in_place(
    bytes: &mut [u8],
    wire: StreamFormatDescriptor,
    gain: f32,
) {
    if (gain - 1.0).abs() < 1e-5 {
        return;
    }
    let g = gain.clamp(0.0, 1.0);
    if wire.is_float {
        if wire.bits_per_sample == 32 {
            for chunk in bytes.as_chunks_mut::<4>().0 {
                let v = f32::from_le_bytes(*chunk) * g;
                *chunk = v.to_le_bytes();
            }
        }
        return;
    }

    let g64 = g as f64;
    match wire.bits_per_sample {
        16 => {
            for chunk in bytes.as_chunks_mut::<2>().0 {
                let s = i16::from_le_bytes(*chunk) as f64;
                let v = (s * g64).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
                *chunk = v.to_le_bytes();
            }
        }
        24 => {
            for chunk in bytes.as_chunks_mut::<3>().0 {
                let raw = (chunk[0] as u32) | ((chunk[1] as u32) << 8) | ((chunk[2] as u32) << 16);
                let signed = if (raw & 0x0080_0000) != 0 {
                    (raw | 0xFF00_0000) as i32
                } else {
                    raw as i32
                };
                let v = (signed as f64 * g64)
                    .round()
                    .clamp(-8_388_608.0, 8_388_607.0) as i32;
                let out = v.to_le_bytes();
                chunk[0] = out[0];
                chunk[1] = out[1];
                chunk[2] = out[2];
            }
        }
        32 => {
            let mask_24 = wire.valid_bits_per_sample == 24;
            for chunk in bytes.as_chunks_mut::<4>().0 {
                let s = i32::from_le_bytes(*chunk) as f64;
                let mut v = (s * g64).round().clamp(i32::MIN as f64, i32::MAX as f64) as i32;
                if mask_24 {
                    v &= !0xFF;
                }
                *chunk = v.to_le_bytes();
            }
        }
        _ => {}
    }
}

/// Extracts the raw Windows `HRESULT` directly from a `wasapi::WasapiError`, if present.
#[inline]
fn extract_hresult(err: &wasapi::WasapiError) -> Option<i32> {
    match err {
        wasapi::WasapiError::Windows(e) | wasapi::WasapiError::RegisterNotifications(e) => {
            Some(e.code().0)
        }
        _ => None,
    }
}

/// Returns `true` when `err` represents `AUDCLNT_E_DEVICE_IN_USE` (`0x8889000A`).
pub fn is_device_in_use_error(err: &wasapi::WasapiError) -> bool {
    if let Some(hr) = extract_hresult(err) {
        return hr == AUDCLNT_E_DEVICE_IN_USE.0;
    }
    let msg = err.to_string().to_ascii_uppercase();
    let in_use_hex = format!("{:08X}", AUDCLNT_E_DEVICE_IN_USE.0 as u32);
    msg.contains(&in_use_hex) || msg.contains("DEVICE_IN_USE")
}

/// Classifies a WASAPI error into a recoverable `DeviceLost` or fatal stream error,
/// checking the direct `HRESULT` before falling back to message matching.
pub fn classify_wasapi_error(device_id: &str, err: &wasapi::WasapiError) -> StreamExitReason {
    let is_invalidated = if let Some(hr) = extract_hresult(err) {
        hr == AUDCLNT_E_DEVICE_INVALIDATED.0
    } else {
        let msg = err.to_string().to_ascii_uppercase();
        let invalidated_hex = format!("{:08X}", AUDCLNT_E_DEVICE_INVALIDATED.0 as u32);
        msg.contains(&invalidated_hex)
            || msg.contains("DEVICE_INVALIDATED")
            || msg.contains("0x88890004")
    };
    if is_invalidated {
        StreamExitReason::DeviceLost {
            device_id: device_id.to_owned(),
            reason: "DAC disconnected".to_owned(),
        }
    } else {
        StreamExitReason::Error(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_silence_or_dop_alternates_markers_for_i24_and_i24in32() {
        let mut dop_phase = false;
        let i24_wire = StreamFormatDescriptor {
            sample_rate: 176_400,
            channels: 2,
            bits_per_sample: 24,
            valid_bits_per_sample: 24,
            is_float: false,
            is_dop: true,
            is_native_dsd: false,
        };
        let mut buf24 = vec![0xAAu8; 3 * 2 * 4]; // 4 stereo frames
        fill_silence_or_dop(&mut buf24, i24_wire, &mut dop_phase);
        let expected_24 = [
            0x69, 0x69, 0x05, 0x69, 0x69, 0x05,
            0x69, 0x69, 0xFA, 0x69, 0x69, 0xFA,
            0x69, 0x69, 0x05, 0x69, 0x69, 0x05,
            0x69, 0x69, 0xFA, 0x69, 0x69, 0xFA,
        ];
        assert_eq!(buf24, expected_24);
        assert!(!dop_phase);

        let i24in32_wire = StreamFormatDescriptor {
            sample_rate: 176_400,
            channels: 2,
            bits_per_sample: 32,
            valid_bits_per_sample: 24,
            is_float: false,
            is_dop: true,
            is_native_dsd: false,
        };
        let mut buf32 = vec![0xAAu8; 4 * 2 * 2]; // 2 stereo frames
        fill_silence_or_dop(&mut buf32, i24in32_wire, &mut dop_phase);
        let expected_32 = [
            0x00, 0x69, 0x69, 0x05, 0x00, 0x69, 0x69, 0x05,
            0x00, 0x69, 0x69, 0xFA, 0x00, 0x69, 0x69, 0xFA,
        ];
        assert_eq!(buf32, expected_32);

        // Non-DoP silence stays pure zeros.
        let pcm_wire = StreamFormatDescriptor {
            is_dop: false,
            ..i24in32_wire
        };
        let mut pcm_buf = vec![0x55u8; 16];
        fill_silence_or_dop(&mut pcm_buf, pcm_wire, &mut dop_phase);
        assert!(pcm_buf.iter().all(|&b| b == 0));

        // sync_dop_phase flips after seeing last frame's marker.
        let mut phase = false;
        sync_dop_phase(&expected_24[..6], i24_wire, &mut phase);
        assert!(phase);
        sync_dop_phase(&expected_24[..12], i24_wire, &mut phase);
        assert!(!phase);
    }
}
