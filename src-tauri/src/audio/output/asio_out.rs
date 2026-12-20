//! Pure-Rust Windows x64 COM `IASIO` output backend supporting Native DSD64/128/256/512
//! and PCM up to 705.6 kHz / 768 kHz.
//!
//! Bypasses `asio-sys` / `bindgen` / Steinberg SDK downloads so Vesper compiles cleanly
//! on `x86_64-pc-windows-gnu` with zero external C++ toolchain requirements.
//!
//! ### Limitation: Single Active Stream
//! Steinberg's C `ASIOCallbacks` interface carries no user-data pointer, so only **one active
//! ASIO stream is supported at a time**. Attempts to open a second concurrent ASIO stream fail
//! cleanly with a descriptive error rather than overwriting `ACTIVE_ASIO_CTX`.
//!
//! ### COM Apartment Decision
//! Most vendor ASIO drivers expect an **STA** (`COINIT_APARTMENTTHREADED`) apartment on the
//! thread that creates the COM object. `run_asio_render_loop` therefore stays in STA and runs
//! a lightweight non-blocking `PeekMessageW` / `DispatchMessageW` pump every 5 ms while waiting.
//!
//! ### Real-Time Guarantees Inside `asio_buffer_switch`
//! - Zero heap allocations and zero blocking mutex locks on the hot path.
//! - Every `extern "C"` callback is wrapped in `catch_unwind` so panics can never unwind across
//!   the C ABI boundary into the driver.
//! - Uses `0x69` silence pattern for Native DSD and `0x00` for PCM during underrun/pause.

use std::ffi::{c_char, c_double, c_long, c_void, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use ringbuf::traits::{Consumer, Observer};
use ringbuf::HeapCons;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSIDFromString, CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE,
    KEY_READ, REG_SZ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
};

use crate::audio::output::wasapi_out::{MmcssGuard, RtControl};
use crate::audio::output::{AudioDeviceBackend, AudioDeviceInfo, StreamExitReason};
use crate::audio::types::{AudioError, StreamFormatDescriptor};

// --- Steinberg ASIO 2.3 constants (exact enum order from `asio.h`) ---
const ASE_OK: c_long = 0;
const ASE_SUCCESS: c_long = 0x3f48_47a0;
const ASIO_TRUE: c_long = 1;
const ASIO_FALSE: c_long = 0;

const K_ASIO_SELECTOR_SUPPORTED: c_long = 1;
const K_ASIO_ENGINE_VERSION: c_long = 2;
const K_ASIO_RESET_REQUEST: c_long = 3;
#[allow(dead_code)]
const K_ASIO_BUFFER_SIZE_CHANGE: c_long = 4;
const K_ASIO_RESYNC_REQUEST: c_long = 5;
const K_ASIO_LATENCIES_CHANGED: c_long = 6;
const K_ASIO_SUPPORTS_TIME_INFO: c_long = 7;

const K_ASIO_SET_IO_FORMAT: c_long = 0x2311_1961;
const K_ASIO_FORMAT_PCM: c_long = 0;
const K_ASIO_FORMAT_DSD: c_long = 1;

// ASIO sample types (output little-endian & DSD formats)
const ASIO_ST_INT16_LSB: c_long = 16;
const ASIO_ST_INT24_LSB: c_long = 17;
const ASIO_ST_INT32_LSB: c_long = 18;
const ASIO_ST_FLOAT32_LSB: c_long = 19;
const ASIO_ST_FLOAT64_LSB: c_long = 20;
const ASIO_ST_DSD_INT8_LSB1: c_long = 32;
const ASIO_ST_DSD_INT8_MSB1: c_long = 33;
const ASIO_ST_DSD_INT8_NER8: c_long = 40;

const ASIO_PROBE_RATES: &[u32] = &[
    44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000, 705_600, 768_000,
];

/// Binary `AsioIoFormat` payload passed to `IASIO::future(kAsioSetIoFormat, ...)`.
#[repr(C)]
struct AsioIoFormat {
    format_type: c_long,
    future: [u8; 508],
}

/// Binary `ASIOBufferInfo` struct matching the Steinberg ASIO 2.3 ABI.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AsioBufferInfo {
    is_input: c_long,
    channel_num: c_long,
    buffers: [*mut c_void; 2],
}

/// Binary `ASIOChannelInfo` struct matching the Steinberg ASIO 2.3 ABI.
#[repr(C)]
pub struct AsioChannelInfo {
    channel: c_long,
    is_input: c_long,
    is_active: c_long,
    channel_group: c_long,
    sample_type: c_long,
    name: [c_char; 32],
}

/// Binary `ASIOCallbacks` struct matching the Steinberg ASIO 2.3 ABI.
#[repr(C)]
pub struct AsioCallbacks {
    buffer_switch: extern "C" fn(double_buffer_index: c_long, direct_process: c_long),
    sample_rate_did_change: extern "C" fn(srate: c_double),
    asio_message: extern "C" fn(
        selector: c_long,
        value: c_long,
        message: *mut c_void,
        opt: *mut c_double,
    ) -> c_long,
    buffer_switch_time_info: extern "C" fn(
        params: *mut c_void,
        double_buffer_index: c_long,
        direct_process: c_long,
    ) -> *mut c_void,
}

/// Exact Windows x64 COM `IASIO` vtable layout (`IUnknown` + 21 `IASIO` methods).
#[repr(C)]
pub struct IAsioVtbl {
    // IUnknown
    pub query_interface:
        unsafe extern "system" fn(*mut IAsioRaw, *const GUID, *mut *mut c_void) -> c_long,
    pub add_ref: unsafe extern "system" fn(*mut IAsioRaw) -> u32,
    pub release: unsafe extern "system" fn(*mut IAsioRaw) -> u32,
    // IASIO
    pub init: unsafe extern "system" fn(*mut IAsioRaw, *mut c_void) -> c_long,
    pub get_driver_name: unsafe extern "system" fn(*mut IAsioRaw, *mut c_char),
    pub get_driver_version: unsafe extern "system" fn(*mut IAsioRaw) -> c_long,
    pub get_error_message: unsafe extern "system" fn(*mut IAsioRaw, *mut c_char),
    pub start: unsafe extern "system" fn(*mut IAsioRaw) -> c_long,
    pub stop: unsafe extern "system" fn(*mut IAsioRaw) -> c_long,
    pub get_channels: unsafe extern "system" fn(*mut IAsioRaw, *mut c_long, *mut c_long) -> c_long,
    pub get_latencies: unsafe extern "system" fn(*mut IAsioRaw, *mut c_long, *mut c_long) -> c_long,
    pub get_buffer_size: unsafe extern "system" fn(
        *mut IAsioRaw,
        *mut c_long,
        *mut c_long,
        *mut c_long,
        *mut c_long,
    ) -> c_long,
    pub can_sample_rate: unsafe extern "system" fn(*mut IAsioRaw, c_double) -> c_long,
    pub get_sample_rate: unsafe extern "system" fn(*mut IAsioRaw, *mut c_double) -> c_long,
    pub set_sample_rate: unsafe extern "system" fn(*mut IAsioRaw, c_double) -> c_long,
    pub get_clock_sources:
        unsafe extern "system" fn(*mut IAsioRaw, *mut c_void, *mut c_long) -> c_long,
    pub set_clock_source: unsafe extern "system" fn(*mut IAsioRaw, c_long) -> c_long,
    pub get_sample_position:
        unsafe extern "system" fn(*mut IAsioRaw, *mut c_void, *mut c_void) -> c_long,
    pub get_channel_info: unsafe extern "system" fn(*mut IAsioRaw, *mut AsioChannelInfo) -> c_long,
    pub create_buffers: unsafe extern "system" fn(
        *mut IAsioRaw,
        *mut AsioBufferInfo,
        c_long,
        c_long,
        *mut AsioCallbacks,
    ) -> c_long,
    pub dispose_buffers: unsafe extern "system" fn(*mut IAsioRaw) -> c_long,
    pub control_panel: unsafe extern "system" fn(*mut IAsioRaw) -> c_long,
    pub future: unsafe extern "system" fn(*mut IAsioRaw, c_long, *mut c_void) -> c_long,
    pub output_ready: unsafe extern "system" fn(*mut IAsioRaw) -> c_long,
}

/// Raw COM object pointer wrapper for `IASIO`.
#[repr(C)]
pub struct IAsioRaw {
    pub vtbl: *const IAsioVtbl,
}

/// Returns the expected number of `IASIO` vtable slots (3 `IUnknown` + 21 `IASIO` = 24).
pub const fn asio_vtable_slot_count() -> usize {
    std::mem::size_of::<IAsioVtbl>() / std::mem::size_of::<usize>()
}

/// Registry-discovered ASIO driver entry.
#[derive(Debug, Clone)]
pub struct AsioDriverEntry {
    pub name: String,
    pub description: String,
    pub clsid_str: String,
}

/// Enumerates all ASIO drivers registered under `HKLM\SOFTWARE\ASIO`.
///
/// Safe on machines with zero ASIO drivers installed (returns empty `Vec`, never panics).
pub fn list_asio_drivers() -> Vec<AsioDriverEntry> {
    let mut drivers = Vec::new();
    let root_name: Vec<u16> = "SOFTWARE\\ASIO"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut hroot = HKEY::default();

    // SAFETY: Read-only registry enumeration with properly null-terminated UTF-16 strings.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(root_name.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hroot,
        )
    };
    if status.is_err() {
        return drivers;
    }

    let mut index = 0u32;
    let mut name_buf = [0u16; 256];
    loop {
        let mut name_len = name_buf.len() as u32;
        // SAFETY: `name_buf` has `name_len` UTF-16 code units available.
        let res = unsafe {
            RegEnumKeyExW(
                hroot,
                index,
                Some(windows::core::PWSTR(name_buf.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            )
        };
        if res.is_err() {
            break;
        }
        index += 1;

        let key_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        let sub_path: Vec<u16> = format!("SOFTWARE\\ASIO\\{key_name}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut hsub = HKEY::default();
        // SAFETY: Null-terminated UTF-16 subkey path opened read-only.
        if unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(sub_path.as_ptr()),
                Some(0),
                KEY_READ,
                &mut hsub,
            )
        }
        .is_err()
        {
            continue;
        }

        let clsid = read_reg_sz(hsub, "CLSID");
        let desc = read_reg_sz(hsub, "Description").unwrap_or_else(|| key_name.clone());
        // SAFETY: `hsub` was opened above and is closed exactly once.
        unsafe {
            let _ = RegCloseKey(hsub);
        }

        if let Some(clsid_str) = clsid {
            drivers.push(AsioDriverEntry {
                name: key_name,
                description: desc,
                clsid_str,
            });
        }
    }

    // SAFETY: `hroot` was opened above and is closed exactly once.
    unsafe {
        let _ = RegCloseKey(hroot);
    }
    drivers
}

/// Converts discovered ASIO drivers into Vesper's unified [`AudioDeviceInfo`] list.
pub fn list_asio_devices() -> Vec<AudioDeviceInfo> {
    list_asio_drivers()
        .into_iter()
        .map(|d| AudioDeviceInfo {
            id: format!("asio:{}", d.clsid_str),
            name: format!("{} (ASIO)", d.name),
            description: d.description,
            is_default: false,
            supported_exclusive_rates: ASIO_PROBE_RATES.to_vec(),
            mix_rate: 44_100,
            mix_channels: 2,
            backend: AudioDeviceBackend::Asio,
            supports_native_dsd: true,
            supports_hardware_volume: false,
        })
        .collect()
}

fn read_reg_sz(hkey: HKEY, value_name: &str) -> Option<String> {
    let wname: Vec<u16> = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut val_type = 0u32;
    let mut buf = [0u16; 256];
    let mut byte_len = (buf.len() * 2) as u32;
    // SAFETY: Stack buffer size matches `byte_len` in bytes.
    let res = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut val_type as *mut u32 as *mut _),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut byte_len),
        )
    };
    if res.is_err() || val_type != REG_SZ.0 {
        return None;
    }
    let u16_len = (byte_len as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..u16_len]);
    Some(s.trim_end_matches('\0').to_owned())
}

/// Parses an ASIO device ID (`asio:{GUID}`) into a Windows COM [`GUID`].
pub fn parse_asio_clsid(device_id: &str) -> Result<GUID, AudioError> {
    let raw = device_id.strip_prefix("asio:").unwrap_or(device_id);
    let wide: Vec<u16> = raw.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: Null-terminated UTF-16 string passed to `CLSIDFromString`.
    unsafe { CLSIDFromString(PCWSTR(wide.as_ptr())) }
        .map_err(|e| AudioError::Output(format!("invalid ASIO CLSID '{raw}': {e}")))
}

/// Opens the native ASIO driver Control Panel dialog for `device_id`.
pub fn open_asio_control_panel(device_id: &str, hwnd: isize) -> Result<(), AudioError> {
    let clsid = parse_asio_clsid(device_id)?;
    let _sta = StaGuard::enter();
    let raw = instantiate_asio(&clsid)?;
    // SAFETY: `raw` is a valid non-null `IASIO` COM pointer returned by `instantiate_asio`.
    let vtbl = unsafe { &*(*raw).vtbl };
    // SAFETY: Calling `IASIO::init` with caller HWND on the STA thread.
    let ok = unsafe { (vtbl.init)(raw, hwnd as *mut c_void) };
    if ok == ASIO_TRUE {
        // SAFETY: Driver initialized successfully; invoke its native control panel dialog.
        let res = unsafe { (vtbl.control_panel)(raw) };
        // SAFETY: Balances the reference returned by `instantiate_asio`.
        unsafe {
            (vtbl.release)(raw);
        }
        if res == ASE_OK || res == ASE_SUCCESS {
            Ok(())
        } else {
            Err(AudioError::Output(format!(
                "ASIO controlPanel returned {res}"
            )))
        }
    } else {
        let msg = get_driver_error(raw);
        // SAFETY: Balances the reference returned by `instantiate_asio`.
        unsafe {
            (vtbl.release)(raw);
        }
        Err(AudioError::Output(format!("ASIO init failed: {msg}")))
    }
}

struct StaGuard;
impl StaGuard {
    fn enter() -> Self {
        // SAFETY: Initializes an STA COM apartment required by vendor ASIO drivers.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        Self
    }
}
impl Drop for StaGuard {
    fn drop(&mut self) {
        // SAFETY: Balances `CoInitializeEx` on the same thread.
        unsafe {
            CoUninitialize();
        }
    }
}

/// Pumps pending STA Win32 messages (bounded to avoid starving audio loop control checks).
fn pump_sta_messages() {
    let mut msg = MSG::default();
    for _ in 0..16 {
        // SAFETY: Non-blocking `PeekMessageW` on the STA thread that owns the ASIO COM object.
        let has_msg = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() };
        if !has_msg {
            break;
        }
        // SAFETY: Dispatches the message just popped for this thread's STA apartment.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn instantiate_asio(clsid: &GUID) -> Result<*mut IAsioRaw, AudioError> {
    // Steinberg ASIO COM drivers expose `IASIO` with IID identical to their CLSID.
    let mut ptr_out: *mut c_void = ptr::null_mut();
    // SAFETY: Standard COM in-process instantiation; validated non-null on success.
    let hr = unsafe { CoCreateInstance::<_, windows::core::IUnknown>(clsid, None, CLSCTX_INPROC_SERVER) }
        .map_err(|e| AudioError::Output(format!("ASIO CoCreateInstance failed: {e}")))?;
    // SAFETY: `IUnknown` is a `#[repr(transparent)]` wrapper around a COM interface pointer.
    let unk_raw = unsafe { std::mem::transmute_copy::<windows::core::IUnknown, *mut IAsioRaw>(&hr) };
    // SAFETY: `unk_raw` is valid for the lifetime of `hr`; `ptr_out` receives the AddRef'd interface.
    let qi_res = unsafe { ((*(*unk_raw).vtbl).query_interface)(unk_raw, clsid, &mut ptr_out) };
    if qi_res != 0 || ptr_out.is_null() {
        return Err(AudioError::Output(format!(
            "ASIO QueryInterface failed (0x{qi_res:08X})"
        )));
    }
    Ok(ptr_out as *mut IAsioRaw)
}

fn get_driver_error(raw: *mut IAsioRaw) -> String {
    let mut buf = [0i8; 124];
    // SAFETY: `buf` matches Steinberg's 124-byte `getErrorMessage` output buffer contract.
    unsafe {
        ((*(*raw).vtbl).get_error_message)(raw, buf.as_mut_ptr());
        CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
    }
}

/// Real-time lock-free state accessed by Steinberg's C `bufferSwitch` callback.
struct AsioRtContext {
    cons: *mut HeapCons<u8>,
    rt: *const RtControl,
    reset_requested: AtomicBool,
    reconfigure_requested: AtomicBool,
    callback_panicked: AtomicBool,
    shutting_down: AtomicBool,
    callback_in_flight: AtomicUsize,
    buffers: Vec<AsioBufferInfo>,
    sample_type: c_long,
    channels: usize,
    buffer_frames: usize,
    wire: StreamFormatDescriptor,
    staging: Vec<u8>,
}

/// Global single-stream context pointer (Steinberg's callbacks carry no user-data pointer).
static ACTIVE_ASIO_CTX: AtomicPtr<AsioRtContext> = AtomicPtr::new(ptr::null_mut());
/// Enforces at most one active ASIO stream at a time across the process.
static ASIO_STREAM_ACTIVE: AtomicBool = AtomicBool::new(false);

struct AsioStreamSlotGuard;
impl AsioStreamSlotGuard {
    fn try_acquire() -> Option<Self> {
        ASIO_STREAM_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }
}
impl Drop for AsioStreamSlotGuard {
    fn drop(&mut self) {
        ASIO_STREAM_ACTIVE.store(false, Ordering::Release);
    }
}

struct InFlightGuard<'a>(&'a AtomicUsize);
impl<'a> InFlightGuard<'a> {
    fn enter(counter: &'a AtomicUsize) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self(counter)
    }
}
impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

#[inline]
const fn silence_byte_for_wire(wire: StreamFormatDescriptor) -> u8 {
    if wire.is_native_dsd {
        0x69
    } else {
        0x00
    }
}

#[inline]
fn record_underrun(rt: &RtControl, needed_bytes: usize, read_bytes: usize, block_align: usize) {
    if read_bytes < needed_bytes && !rt.drain_before_exit.load(Ordering::Relaxed) {
        rt.underrun_count.fetch_add(1, Ordering::Relaxed);
        let missing_frames = ((needed_bytes - read_bytes) / block_align.max(1)) as u64;
        if missing_frames > 0 {
            rt.underrun_frames.fetch_add(missing_frames, Ordering::Relaxed);
        }
    }
}

fn mark_callback_panic(ctx_ptr: *mut AsioRtContext) {
    if !ctx_ptr.is_null() {
        // SAFETY: `ctx_ptr` is kept alive until shutdown drains `callback_in_flight`.
        unsafe {
            (*ctx_ptr).callback_panicked.store(true, Ordering::Release);
            (*ctx_ptr).reset_requested.store(true, Ordering::Release);
        }
    }
}

extern "C" fn asio_buffer_switch(double_buffer_index: c_long, _direct_process: c_long) {
    let ctx_ptr = ACTIVE_ASIO_CTX.load(Ordering::Acquire);
    if ctx_ptr.is_null() {
        return;
    }
    let res = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `ctx_ptr` remains alive until `stop` returns and `callback_in_flight` hits 0.
        let ctx = unsafe { &mut *ctx_ptr };
        let _in_flight = InFlightGuard::enter(&ctx.callback_in_flight);
        if ctx.shutting_down.load(Ordering::Acquire) {
            return;
        }
        // SAFETY: `ctx.rt` and `ctx.cons` live for the entire `run_asio_render_loop` frame.
        let rt = unsafe { &*ctx.rt };
        // SAFETY: `cons` is exclusively accessed by the driver's single audio callback thread
        // while the ASIO stream is active.
        let cons = unsafe { &mut *ctx.cons };
        let buf_idx = (double_buffer_index & 1) as usize;

        let frames = ctx.buffer_frames;
        let ch = ctx.channels.min(ctx.buffers.len());
        let wire_bps = (ctx.wire.bits_per_sample as usize / 8).max(1);
        let block_align = wire_bps * ch;
        let needed_bytes = frames * block_align;

        let paused = rt.paused.load(Ordering::Relaxed);
        let stopping = rt.stop.load(Ordering::Relaxed);
        let available = cons.occupied_len();
        let aligned_avail = (available / block_align) * block_align;

        let silence_byte = silence_byte_for_wire(ctx.wire);

        if paused || stopping || ctx.staging.len() < needed_bytes {
            for binfo in ctx.buffers.iter().take(ch) {
                let dst = binfo.buffers[buf_idx] as *mut u8;
                if !dst.is_null() {
                    let dst_bytes = frames * asio_sample_bytes(ctx.sample_type);
                    // SAFETY: Driver guarantees `dst` holds `frames * asio_sample_bytes` bytes.
                    unsafe {
                        ptr::write_bytes(dst, silence_byte, dst_bytes);
                    }
                }
            }
            return;
        }

        let to_read = needed_bytes.min(aligned_avail);
        let read = if to_read > 0 {
            cons.pop_slice(&mut ctx.staging[..to_read])
        } else {
            0
        };
        if read < needed_bytes {
            ctx.staging[read..needed_bytes].fill(silence_byte);
            record_underrun(rt, needed_bytes, read, block_align);
        }

        let frames_played = (read / block_align) as u64;
        if frames_played > 0 {
            rt.played_frames.fetch_add(frames_played, Ordering::Relaxed);
        }

        // De-interleave from Vesper wire format into ASIO driver channel buffers (zero alloc).
        write_asio_channels(
            &ctx.staging[..needed_bytes],
            &ctx.buffers[..ch],
            buf_idx,
            frames,
            ch,
            ctx.wire,
            ctx.sample_type,
        );
    }));
    if res.is_err() {
        mark_callback_panic(ctx_ptr);
    }
}

extern "C" fn asio_sample_rate_did_change(_srate: c_double) {
    let ctx_ptr = ACTIVE_ASIO_CTX.load(Ordering::Acquire);
    if ctx_ptr.is_null() {
        return;
    }
    let res = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `ctx_ptr` remains alive until shutdown completes.
        let ctx = unsafe { &*ctx_ptr };
        let _in_flight = InFlightGuard::enter(&ctx.callback_in_flight);
        if !ctx.shutting_down.load(Ordering::Acquire) {
            ctx.reconfigure_requested.store(true, Ordering::Release);
        }
    }));
    if res.is_err() {
        mark_callback_panic(ctx_ptr);
    }
}

fn handle_asio_message_selector(selector: c_long, value: c_long) -> c_long {
    match selector {
        K_ASIO_SELECTOR_SUPPORTED => match value {
            K_ASIO_ENGINE_VERSION
            | K_ASIO_RESET_REQUEST
            | K_ASIO_RESYNC_REQUEST
            | K_ASIO_LATENCIES_CHANGED
            | K_ASIO_SUPPORTS_TIME_INFO => 1,
            _ => 0,
        },
        K_ASIO_ENGINE_VERSION => 2,
        K_ASIO_RESET_REQUEST => {
            let ctx_ptr = ACTIVE_ASIO_CTX.load(Ordering::Acquire);
            if !ctx_ptr.is_null() {
                // SAFETY: `ctx_ptr` remains alive until shutdown drains `callback_in_flight`.
                let ctx = unsafe { &*ctx_ptr };
                let _in_flight = InFlightGuard::enter(&ctx.callback_in_flight);
                if !ctx.shutting_down.load(Ordering::Acquire) {
                    ctx.reset_requested.store(true, Ordering::Release);
                }
            }
            1
        }
        K_ASIO_RESYNC_REQUEST | K_ASIO_LATENCIES_CHANGED => {
            let ctx_ptr = ACTIVE_ASIO_CTX.load(Ordering::Acquire);
            if !ctx_ptr.is_null() {
                // SAFETY: `ctx_ptr` remains alive until shutdown drains `callback_in_flight`.
                let ctx = unsafe { &*ctx_ptr };
                let _in_flight = InFlightGuard::enter(&ctx.callback_in_flight);
                if !ctx.shutting_down.load(Ordering::Acquire) {
                    ctx.reconfigure_requested.store(true, Ordering::Release);
                }
            }
            1
        }
        _ => 0,
    }
}

extern "C" fn asio_message(
    selector: c_long,
    value: c_long,
    _message: *mut c_void,
    _opt: *mut c_double,
) -> c_long {
    let ctx_ptr = ACTIVE_ASIO_CTX.load(Ordering::Acquire);
    catch_unwind(AssertUnwindSafe(|| handle_asio_message_selector(selector, value))).unwrap_or_else(
        |_| {
            mark_callback_panic(ctx_ptr);
            0
        },
    )
}

extern "C" fn asio_buffer_switch_time_info(
    _params: *mut c_void,
    double_buffer_index: c_long,
    direct_process: c_long,
) -> *mut c_void {
    let ctx_ptr = ACTIVE_ASIO_CTX.load(Ordering::Acquire);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        asio_buffer_switch(double_buffer_index, direct_process);
    }))
    .inspect_err(|_| mark_callback_panic(ctx_ptr));
    ptr::null_mut()
}

const fn asio_sample_bytes(sample_type: c_long) -> usize {
    match sample_type {
        ASIO_ST_DSD_INT8_LSB1 | ASIO_ST_DSD_INT8_MSB1 | ASIO_ST_DSD_INT8_NER8 => 1,
        ASIO_ST_INT16_LSB => 2,
        ASIO_ST_INT24_LSB => 3,
        ASIO_ST_FLOAT64_LSB => 8,
        _ => 4,
    }
}

#[allow(clippy::too_many_arguments)]
fn write_asio_channels(
    src: &[u8],
    buffers: &[AsioBufferInfo],
    buf_idx: usize,
    frames: usize,
    channels: usize,
    wire: StreamFormatDescriptor,
    sample_type: c_long,
) {
    let wire_bps = (wire.bits_per_sample as usize / 8).max(1);
    let frame_stride = wire_bps * channels;

    for (c, binfo) in buffers.iter().enumerate().take(channels) {
        let dst = binfo.buffers[buf_idx] as *mut u8;
        if dst.is_null() {
            continue;
        }
        match sample_type {
            ASIO_ST_DSD_INT8_MSB1 | ASIO_ST_DSD_INT8_NER8 => {
                for f in 0..frames {
                    let b = src[f * frame_stride + c];
                    // SAFETY: Caller guarantees `dst` has space for `frames` DSD bytes.
                    unsafe {
                        *dst.add(f) = b;
                    }
                }
            }
            ASIO_ST_DSD_INT8_LSB1 => {
                for f in 0..frames {
                    let b = src[f * frame_stride + c].reverse_bits();
                    // SAFETY: Caller guarantees `dst` has space for `frames` DSD bytes.
                    unsafe {
                        *dst.add(f) = b;
                    }
                }
            }
            ASIO_ST_INT16_LSB => {
                for f in 0..frames {
                    let off = f * frame_stride + c * wire_bps;
                    let s = read_sample_f64(&src[off..off + wire_bps], wire);
                    let v = (s * 32_767.0).round().clamp(-32_768.0, 32_767.0) as i16;
                    // SAFETY: Caller guarantees `dst` has space for `frames * 2` bytes.
                    unsafe {
                        ptr::copy_nonoverlapping(v.to_le_bytes().as_ptr(), dst.add(f * 2), 2);
                    }
                }
            }
            ASIO_ST_INT24_LSB => {
                for f in 0..frames {
                    let off = f * frame_stride + c * wire_bps;
                    if wire_bps == 3 {
                        // SAFETY: Caller guarantees `dst` has space for `frames * 3` bytes.
                        unsafe {
                            ptr::copy_nonoverlapping(src.as_ptr().add(off), dst.add(f * 3), 3);
                        }
                    } else {
                        let s = read_sample_f64(&src[off..off + wire_bps], wire);
                        let v = (s * 8_388_607.0)
                            .round()
                            .clamp(-8_388_608.0, 8_388_607.0) as i32;
                        // SAFETY: Caller guarantees `dst` has space for `frames * 3` bytes.
                        unsafe {
                            ptr::copy_nonoverlapping(v.to_le_bytes().as_ptr(), dst.add(f * 3), 3);
                        }
                    }
                }
            }
            ASIO_ST_INT32_LSB => {
                for f in 0..frames {
                    let off = f * frame_stride + c * wire_bps;
                    let bytes = if wire_bps == 4 && !wire.is_float {
                        [src[off], src[off + 1], src[off + 2], src[off + 3]]
                    } else {
                        let s = read_sample_f64(&src[off..off + wire_bps], wire);
                        let v = (s * 2_147_483_647.0)
                            .round()
                            .clamp(-2_147_483_648.0, 2_147_483_647.0) as i32;
                        v.to_le_bytes()
                    };
                    // SAFETY: Caller guarantees `dst` has space for `frames * 4` bytes.
                    unsafe {
                        ptr::copy_nonoverlapping(bytes.as_ptr(), dst.add(f * 4), 4);
                    }
                }
            }
            ASIO_ST_FLOAT32_LSB => {
                for f in 0..frames {
                    let off = f * frame_stride + c * wire_bps;
                    let v = read_sample_f64(&src[off..off + wire_bps], wire) as f32;
                    // SAFETY: Caller guarantees `dst` has space for `frames * 4` bytes.
                    unsafe {
                        ptr::copy_nonoverlapping(v.to_le_bytes().as_ptr(), dst.add(f * 4), 4);
                    }
                }
            }
            ASIO_ST_FLOAT64_LSB => {
                for f in 0..frames {
                    let off = f * frame_stride + c * wire_bps;
                    let v = read_sample_f64(&src[off..off + wire_bps], wire);
                    // SAFETY: Caller guarantees `dst` has space for `frames * 8` bytes.
                    unsafe {
                        ptr::copy_nonoverlapping(v.to_le_bytes().as_ptr(), dst.add(f * 8), 8);
                    }
                }
            }
            _ => {}
        }
    }
}

#[inline]
fn read_sample_f64(bytes: &[u8], wire: StreamFormatDescriptor) -> f64 {
    if wire.is_float && bytes.len() == 4 {
        f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f64
    } else if bytes.len() == 2 {
        i16::from_le_bytes([bytes[0], bytes[1]]) as f64 / 32_768.0
    } else if bytes.len() == 3 {
        let mut raw = (bytes[0] as u32) | ((bytes[1] as u32) << 8) | ((bytes[2] as u32) << 16);
        if (raw & 0x0080_0000) != 0 {
            raw |= 0xFF00_0000;
        }
        (raw as i32) as f64 / 8_388_608.0
    } else if bytes.len() == 4 {
        i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f64 / 2_147_483_648.0
    } else {
        0.0
    }
}

/// Runs a dedicated real-time STA COM ASIO render thread until stopped, reset, or unplugged.
///
/// Only one ASIO stream may be active at a time; attempting to open a second returns an error.
pub fn run_asio_render_loop(
    device_id: &str,
    wire: StreamFormatDescriptor,
    cons: &mut HeapCons<u8>,
    rt: &Arc<RtControl>,
) -> StreamExitReason {
    let Some(_slot_guard) = AsioStreamSlotGuard::try_acquire() else {
        return StreamExitReason::Error(
            "another ASIO stream is already active (only one ASIO stream is supported at a time)"
                .to_owned(),
        );
    };

    let clsid = match parse_asio_clsid(device_id) {
        Ok(g) => g,
        Err(e) => return StreamExitReason::Error(e.to_string()),
    };

    let _sta = StaGuard::enter();
    let _mmcss = MmcssGuard::enter_pro_audio();

    let raw = match instantiate_asio(&clsid) {
        Ok(p) => p,
        Err(e) => {
            return StreamExitReason::DeviceLost {
                device_id: device_id.to_owned(),
                reason: e.to_string(),
            }
        }
    };
    // SAFETY: `raw` is a valid non-null `IASIO` COM pointer returned by `instantiate_asio`.
    let vtbl = unsafe { &*(*raw).vtbl };

    let hwnd = HWND::default();
    // SAFETY: Initializes the ASIO driver on the owning STA thread.
    if unsafe { (vtbl.init)(raw, hwnd.0) } != ASIO_TRUE {
        let err = get_driver_error(raw);
        // SAFETY: Balances the reference returned by `instantiate_asio`.
        unsafe { (vtbl.release)(raw) };
        return StreamExitReason::Error(format!("ASIO init failed: {err}"));
    }

    // Switch hardware IO format between Native DSD and PCM via `kAsioSetIoFormat`.
    let mut io_fmt = AsioIoFormat {
        format_type: if wire.is_native_dsd {
            K_ASIO_FORMAT_DSD
        } else {
            K_ASIO_FORMAT_PCM
        },
        future: [0u8; 508],
    };
    // SAFETY: `io_fmt` matches the 512-byte `ASIOIoFormat` ABI struct.
    let _ = unsafe { (vtbl.future)(raw, K_ASIO_SET_IO_FORMAT, &mut io_fmt as *mut _ as *mut c_void) };

    let target_rate = if wire.is_native_dsd {
        (wire.sample_rate * 8) as c_double
    } else {
        wire.sample_rate as c_double
    };

    // SAFETY: Querying and setting the driver's hardware sample rate on the STA thread.
    if unsafe { (vtbl.can_sample_rate)(raw, target_rate) } == ASE_OK {
        let _ = unsafe { (vtbl.set_sample_rate)(raw, target_rate) };
    }

    let mut in_ch = 0 as c_long;
    let mut out_ch = 0 as c_long;
    // SAFETY: Valid stack pointers passed to `getChannels`.
    if unsafe { (vtbl.get_channels)(raw, &mut in_ch, &mut out_ch) } != ASE_OK || out_ch <= 0 {
        // SAFETY: Balances `instantiate_asio`.
        unsafe { (vtbl.release)(raw) };
        return StreamExitReason::Error("ASIO driver reported zero output channels".to_owned());
    }

    let ch = (wire.channels as usize).min(out_ch as usize);
    let mut min_sz = 0 as c_long;
    let mut max_sz = 0 as c_long;
    let mut pref_sz = 0 as c_long;
    let mut gran = 0 as c_long;
    // SAFETY: Valid stack pointers passed to `getBufferSize`.
    let _ = unsafe { (vtbl.get_buffer_size)(raw, &mut min_sz, &mut max_sz, &mut pref_sz, &mut gran) };
    let buffer_frames = if pref_sz > 0 { pref_sz } else { 512 }.clamp(64, 8192);

    let mut buf_infos: Vec<AsioBufferInfo> = (0..ch)
        .map(|i| AsioBufferInfo {
            is_input: ASIO_FALSE,
            channel_num: i as c_long,
            buffers: [ptr::null_mut(); 2],
        })
        .collect();

    let mut callbacks = AsioCallbacks {
        buffer_switch: asio_buffer_switch,
        sample_rate_did_change: asio_sample_rate_did_change,
        asio_message,
        buffer_switch_time_info: asio_buffer_switch_time_info,
    };

    // SAFETY: `buf_infos` has `ch` entries and `callbacks` remains pinned for stream lifetime.
    let create_res = unsafe {
        (vtbl.create_buffers)(
            raw,
            buf_infos.as_mut_ptr(),
            ch as c_long,
            buffer_frames,
            &mut callbacks,
        )
    };
    if create_res != ASE_OK {
        let err = get_driver_error(raw);
        // SAFETY: Balances `instantiate_asio`.
        unsafe { (vtbl.release)(raw) };
        return StreamExitReason::Error(format!("ASIO createBuffers failed: {err}"));
    }

    let mut ch_info = AsioChannelInfo {
        channel: 0,
        is_input: ASIO_FALSE,
        is_active: ASIO_FALSE,
        channel_group: 0,
        sample_type: ASIO_ST_INT32_LSB,
        name: [0; 32],
    };
    // SAFETY: Valid `AsioChannelInfo` stack struct passed to `getChannelInfo`.
    let _ = unsafe { (vtbl.get_channel_info)(raw, &mut ch_info) };

    let staging_bytes = buffer_frames as usize * ch * (wire.bits_per_sample as usize / 8).max(1);
    let mut ctx = Box::new(AsioRtContext {
        cons: cons as *mut HeapCons<u8>,
        rt: Arc::as_ptr(rt),
        reset_requested: AtomicBool::new(false),
        reconfigure_requested: AtomicBool::new(false),
        callback_panicked: AtomicBool::new(false),
        shutting_down: AtomicBool::new(false),
        callback_in_flight: AtomicUsize::new(0),
        buffers: buf_infos,
        sample_type: ch_info.sample_type,
        channels: ch,
        buffer_frames: buffer_frames as usize,
        wire,
        staging: vec![0u8; staging_bytes],
    });

    ACTIVE_ASIO_CTX.store(&mut *ctx, Ordering::Release);

    // SAFETY: Buffers and `ACTIVE_ASIO_CTX` are fully initialized before starting callbacks.
    if unsafe { (vtbl.start)(raw) } != ASE_OK {
        let err = get_driver_error(raw);
        ACTIVE_ASIO_CTX.store(ptr::null_mut(), Ordering::Release);
        // SAFETY: Releases driver buffers and COM reference on failed start.
        unsafe {
            let _ = (vtbl.dispose_buffers)(raw);
            (vtbl.release)(raw);
        }
        return StreamExitReason::Error(format!("ASIO start failed: {err}"));
    }

    let exit_reason = loop {
        pump_sta_messages();
        if rt.stop.load(Ordering::Acquire) {
            break StreamExitReason::Stopped;
        }
        if rt.reconfigure.load(Ordering::Acquire)
            || ctx.reconfigure_requested.load(Ordering::Acquire)
        {
            break StreamExitReason::Reconfigure;
        }
        if ctx.reset_requested.load(Ordering::Acquire) {
            let reason = if ctx.callback_panicked.load(Ordering::Acquire) {
                "ASIO callback error — stream reset"
            } else {
                "ASIO device reset or disconnected"
            };
            break StreamExitReason::DeviceLost {
                device_id: device_id.to_owned(),
                reason: reason.to_owned(),
            };
        }
        if rt.drain_before_exit.load(Ordering::Acquire) && cons.occupied_len() == 0 {
            thread::sleep(Duration::from_millis(20));
            break StreamExitReason::Stopped;
        }
        thread::sleep(Duration::from_millis(5));
    };

    // Signal shutdown first so any racing callback exits early, stop driver, then wait up to
    // 200 ms for any in-flight callback to finish before clearing `ACTIVE_ASIO_CTX` and freeing.
    ctx.shutting_down.store(true, Ordering::Release);
    // SAFETY: Stops driver audio callbacks on the owning STA thread.
    unsafe {
        let _ = (vtbl.stop)(raw);
    }
    let drain_deadline = Instant::now() + Duration::from_millis(200);
    while ctx.callback_in_flight.load(Ordering::Acquire) > 0 && Instant::now() < drain_deadline {
        thread::sleep(Duration::from_millis(1));
    }
    ACTIVE_ASIO_CTX.store(ptr::null_mut(), Ordering::Release);

    // SAFETY: Driver is stopped and pointer cleared; dispose buffers and release COM object.
    unsafe {
        let _ = (vtbl.dispose_buffers)(raw);
        (vtbl.release)(raw);
    }
    drop(ctx);
    exit_reason
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_desc(bits: u16, is_float: bool, is_native_dsd: bool) -> StreamFormatDescriptor {
        StreamFormatDescriptor {
            sample_rate: 48_000,
            channels: 2,
            bits_per_sample: bits,
            valid_bits_per_sample: bits,
            is_float,
            is_dop: false,
            is_native_dsd,
        }
    }

    fn make_buf_infos(left: &mut [u8], right: &mut [u8]) -> [AsioBufferInfo; 2] {
        [
            AsioBufferInfo {
                is_input: ASIO_FALSE,
                channel_num: 0,
                buffers: [left.as_mut_ptr() as *mut c_void, ptr::null_mut()],
            },
            AsioBufferInfo {
                is_input: ASIO_FALSE,
                channel_num: 1,
                buffers: [right.as_mut_ptr() as *mut c_void, ptr::null_mut()],
            },
        ]
    }

    #[test]
    fn write_asio_channels_all_pcm_and_dsd_formats_odd_frame_count() {
        let frames = 7usize; // Odd frame count verifies per-channel alignment & stride.

        // 1. Int16 LSB (from 16-bit PCM)
        let mut src16 = Vec::new();
        for f in 0..frames {
            let l = ((f as i16) + 1) * 1000;
            let r = -((f as i16) + 1) * 500;
            src16.extend_from_slice(&l.to_le_bytes());
            src16.extend_from_slice(&r.to_le_bytes());
        }
        let (mut l16, mut r16) = (vec![0u8; frames * 2], vec![0u8; frames * 2]);
        let infos = make_buf_infos(&mut l16, &mut r16);
        write_asio_channels(&src16, &infos, 0, frames, 2, make_desc(16, false, false), ASIO_ST_INT16_LSB);
        assert_eq!(i16::from_le_bytes([l16[0], l16[1]]), 1000);
        assert_eq!(i16::from_le_bytes([r16[12], r16[13]]), -3500);

        // 2. Int24 LSB (from packed 24-bit PCM)
        let mut src24 = Vec::new();
        for f in 0..frames {
            let l = ((f as i32) + 1) * 100_000;
            let r = -((f as i32) + 1) * 50_000;
            src24.extend_from_slice(&l.to_le_bytes()[..3]);
            src24.extend_from_slice(&r.to_le_bytes()[..3]);
        }
        let (mut l24, mut r24) = (vec![0u8; frames * 3], vec![0u8; frames * 3]);
        let infos = make_buf_infos(&mut l24, &mut r24);
        write_asio_channels(&src24, &infos, 0, frames, 2, make_desc(24, false, false), ASIO_ST_INT24_LSB);
        assert_eq!(&l24[0..3], &100_000_i32.to_le_bytes()[..3]);
        assert_eq!(&r24[(frames - 1) * 3..], &(-350_000_i32).to_le_bytes()[..3]);

        // 3. Int32 LSB (from 32-bit int PCM)
        let mut src32 = Vec::new();
        for f in 0..frames {
            let l = ((f as i32) + 1) * 1_000_000;
            let r = -((f as i32) + 1) * 2_000_000;
            src32.extend_from_slice(&l.to_le_bytes());
            src32.extend_from_slice(&r.to_le_bytes());
        }
        let (mut l32, mut r32) = (vec![0u8; frames * 4], vec![0u8; frames * 4]);
        let infos = make_buf_infos(&mut l32, &mut r32);
        write_asio_channels(&src32, &infos, 0, frames, 2, make_desc(32, false, false), ASIO_ST_INT32_LSB);
        assert_eq!(i32::from_le_bytes([l32[0], l32[1], l32[2], l32[3]]), 1_000_000);
        assert_eq!(
            i32::from_le_bytes([r32[24], r32[25], r32[26], r32[27]]),
            -14_000_000
        );

        // 4. Float32 LSB (from 32-bit float)
        let mut srcf = Vec::new();
        for f in 0..frames {
            let l = 0.1 * (f as f32 + 1.0);
            let r = -0.1 * (f as f32 + 1.0);
            srcf.extend_from_slice(&l.to_le_bytes());
            srcf.extend_from_slice(&r.to_le_bytes());
        }
        let (mut lf32, mut rf32) = (vec![0u8; frames * 4], vec![0u8; frames * 4]);
        let infos = make_buf_infos(&mut lf32, &mut rf32);
        write_asio_channels(&srcf, &infos, 0, frames, 2, make_desc(32, true, false), ASIO_ST_FLOAT32_LSB);
        assert!((f32::from_le_bytes([lf32[0], lf32[1], lf32[2], lf32[3]]) - 0.1).abs() < 1e-6);
        assert!((f32::from_le_bytes([rf32[24], rf32[25], rf32[26], rf32[27]]) + 0.7).abs() < 1e-6);

        // 5. Float64 LSB (from 32-bit float)
        let (mut lf64, mut rf64) = (vec![0u8; frames * 8], vec![0u8; frames * 8]);
        let infos = make_buf_infos(&mut lf64, &mut rf64);
        write_asio_channels(&srcf, &infos, 0, frames, 2, make_desc(32, true, false), ASIO_ST_FLOAT64_LSB);
        let l64_0 = f64::from_le_bytes([
            lf64[0], lf64[1], lf64[2], lf64[3], lf64[4], lf64[5], lf64[6], lf64[7],
        ]);
        assert!((l64_0 - 0.1).abs() < 1e-6);

        // 6. DSD Int8 MSB1 / NER8 / LSB1
        let src_dsd: Vec<u8> = (0..frames)
            .flat_map(|f| [0x80u8.wrapping_add(f as u8), 0x69u8])
            .collect();
        let (mut l_msb, mut r_msb) = (vec![0u8; frames], vec![0u8; frames]);
        let infos = make_buf_infos(&mut l_msb, &mut r_msb);
        write_asio_channels(&src_dsd, &infos, 0, frames, 2, make_desc(8, false, true), ASIO_ST_DSD_INT8_MSB1);
        assert_eq!(l_msb[0], 0x80);
        assert_eq!(l_msb[6], 0x86);
        assert_eq!(r_msb, vec![0x69; frames]);

        let (mut l_ner, mut r_ner) = (vec![0u8; frames], vec![0u8; frames]);
        let infos = make_buf_infos(&mut l_ner, &mut r_ner);
        write_asio_channels(&src_dsd, &infos, 0, frames, 2, make_desc(8, false, true), ASIO_ST_DSD_INT8_NER8);
        assert_eq!(l_ner, l_msb);

        let (mut l_lsb, mut r_lsb) = (vec![0u8; frames], vec![0u8; frames]);
        let infos = make_buf_infos(&mut l_lsb, &mut r_lsb);
        write_asio_channels(&src_dsd, &infos, 0, frames, 2, make_desc(8, false, true), ASIO_ST_DSD_INT8_LSB1);
        assert_eq!(l_lsb[0], 0x80u8.reverse_bits());
        assert_eq!(r_lsb[0], 0x69u8.reverse_bits());
    }

    #[test]
    fn silence_bytes_and_underrun_accounting() {
        assert_eq!(silence_byte_for_wire(make_desc(8, false, true)), 0x69);
        assert_eq!(silence_byte_for_wire(make_desc(24, false, false)), 0x00);

        let rt = RtControl::default();
        // Partial underrun: needed 64 bytes (8 stereo i32 frames), read 24 bytes (3 frames).
        record_underrun(&rt, 64, 24, 8);
        assert_eq!(rt.underrun_count.load(Ordering::Relaxed), 1);
        assert_eq!(rt.underrun_frames.load(Ordering::Relaxed), 5);

        // Full underrun: needed 64 bytes, read 0 bytes.
        record_underrun(&rt, 64, 0, 8);
        assert_eq!(rt.underrun_count.load(Ordering::Relaxed), 2);
        assert_eq!(rt.underrun_frames.load(Ordering::Relaxed), 13);

        // Suppressed during drain_before_exit.
        rt.drain_before_exit.store(true, Ordering::Relaxed);
        record_underrun(&rt, 64, 0, 8);
        assert_eq!(rt.underrun_count.load(Ordering::Relaxed), 2);
        assert_eq!(rt.underrun_frames.load(Ordering::Relaxed), 13);
    }

    #[test]
    fn asio_selector_constants_and_single_stream_guard() {
        assert_eq!(K_ASIO_RESYNC_REQUEST, 5);
        assert_eq!(K_ASIO_LATENCIES_CHANGED, 6);
        assert_eq!(
            handle_asio_message_selector(K_ASIO_SELECTOR_SUPPORTED, K_ASIO_LATENCIES_CHANGED),
            1
        );
        assert_eq!(
            handle_asio_message_selector(K_ASIO_SELECTOR_SUPPORTED, K_ASIO_RESYNC_REQUEST),
            1
        );

        let _first = AsioStreamSlotGuard::try_acquire().expect("first ASIO slot should acquire");
        assert!(
            AsioStreamSlotGuard::try_acquire().is_none(),
            "second concurrent ASIO slot must be rejected"
        );
    }
}
