//! Windows Core Audio `IAudioEndpointVolume` helper for bit-perfect hardware volume control.
//!
//! Adjusts the DAC/endpoint master volume directly (e.g., UAC2 hardware gain register)
//! without modifying PCM or DSD sample data inside Vesper's audio pipeline.

use windows::core::PCWSTR;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};

use crate::audio::types::AudioError;

fn open_endpoint(device_id: Option<&str>) -> Result<IMMDevice, AudioError> {
    // SAFETY: Initializing COM MTA is idempotent (`RPC_E_CHANGED_MODE` is harmless if STA).
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| AudioError::Output(format!("IMMDeviceEnumerator failed: {e}")))?;
        match device_id {
            Some(id) if !id.is_empty() && !id.starts_with("asio:") => {
                let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
                enumerator
                    .GetDevice(PCWSTR(wide.as_ptr()))
                    .map_err(|e| AudioError::Output(format!("GetDevice failed: {e}")))
            }
            _ => enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(|e| AudioError::Output(format!("GetDefaultAudioEndpoint failed: {e}"))),
        }
    }
}

fn activate_volume(device: &IMMDevice) -> Result<IAudioEndpointVolume, AudioError> {
    // SAFETY: Standard Core Audio COM activation for `IAudioEndpointVolume`.
    unsafe {
        device
            .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
            .map_err(|e| AudioError::Output(format!("IAudioEndpointVolume unavailable: {e}")))
    }
}

/// Returns `true` if the target WASAPI endpoint exposes `IAudioEndpointVolume`.
pub fn probe_hardware_volume_support(device_id: Option<&str>) -> bool {
    let Ok(dev) = open_endpoint(device_id) else {
        return false;
    };
    let Ok(vol) = activate_volume(&dev) else {
        return false;
    };
    // SAFETY: Read-only query on a valid `IAudioEndpointVolume` pointer.
    unsafe { vol.GetMasterVolumeLevelScalar().is_ok() }
}

/// Reads the current master volume scalar (`0.0..=1.0`) from the target endpoint.
pub fn get_endpoint_volume(device_id: Option<&str>) -> Result<f32, AudioError> {
    let dev = open_endpoint(device_id)?;
    let vol = activate_volume(&dev)?;
    // SAFETY: Read-only scalar query.
    let scalar = unsafe { vol.GetMasterVolumeLevelScalar() }
        .map_err(|e| AudioError::Output(format!("GetMasterVolumeLevelScalar failed: {e}")))?;
    Ok(scalar.clamp(0.0, 1.0))
}

/// Sets the master volume scalar (`0.0..=1.0`) on the target endpoint without altering audio samples.
pub fn set_endpoint_volume(device_id: Option<&str>, scalar: f32) -> Result<(), AudioError> {
    let dev = open_endpoint(device_id)?;
    let vol = activate_volume(&dev)?;
    let clamped = scalar.clamp(0.0, 1.0);
    // SAFETY: Setting master scalar volume with null event-context GUID.
    unsafe {
        vol.SetMasterVolumeLevelScalar(clamped, std::ptr::null())
            .map_err(|e| AudioError::Output(format!("SetMasterVolumeLevelScalar failed: {e}")))?;
        let _ = vol.SetMute(clamped <= 0.0001, std::ptr::null());
    }
    Ok(())
}
