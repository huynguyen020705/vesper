//! Audio output device, WASAPI Exclusive, buffer, DSD, and upscaling IPC commands.

use tauri::State;

use crate::audio::output::AudioDeviceInfo;
use crate::audio::types::{
    AudioConfig, DitherMode, DsdMode, FilterPhase, FilterRollOff, OutputMode, UpsamplingMode,
};
use crate::audio::SignalPath;
use crate::state::AppState;

#[tauri::command]
pub fn list_audio_devices(state: State<'_, AppState>) -> Result<Vec<AudioDeviceInfo>, String> {
    state.engine.list_devices().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_audio_config(state: State<'_, AppState>) -> AudioConfig {
    state.engine.config()
}

#[tauri::command]
pub fn get_signal_path(state: State<'_, AppState>) -> Option<SignalPath> {
    state.engine.get_signal_path()
}

#[tauri::command]
pub fn set_output_device(
    state: State<'_, AppState>,
    device_id: Option<String>,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.device_id = device_id;
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn set_output_mode(
    state: State<'_, AppState>,
    mode: OutputMode,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.output_mode = mode;
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn set_buffer_ms(state: State<'_, AppState>, buffer_ms: u32) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.buffer_ms = buffer_ms.clamp(10, 200);
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn set_dsd_mode(state: State<'_, AppState>, mode: DsdMode) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.dsd_mode = mode;
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}

#[tauri::command]
pub fn set_upsampling(
    state: State<'_, AppState>,
    upsampling: UpsamplingMode,
    filter_phase: FilterPhase,
    filter_roll_off: FilterRollOff,
    dither: DitherMode,
) -> Result<AudioConfig, String> {
    let mut cfg = state.engine.config();
    cfg.dsp.upsampling = upsampling;
    cfg.dsp.filter_phase = filter_phase;
    cfg.dsp.filter_roll_off = filter_roll_off;
    cfg.dsp.dither = dither;
    state
        .engine
        .update_config(cfg.clone())
        .map_err(|e| e.to_string())?;
    state.save_config();
    Ok(cfg)
}
